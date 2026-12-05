//! Resize and intersection observers (observe.rs): when entries come, with
//! what, in what order, and what a frame costs.

use crate::*;

const W: f32 = 400.0;
const H: f32 = 300.0;

fn ui_of(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no node #{name}"))
}

fn resize_observer(ui: &mut Ui, resize_box: ResizeBox) -> ObserverId {
    ui.create_observer(&ObserverInfo { resize_box, ..Default::default() }).unwrap()
}

fn intersection_observer(ui: &mut Ui, root: Option<NodeId>, root_margin: &str, thresholds: &[f32]) -> ObserverId {
    ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, root, root_margin, thresholds, ..Default::default() }).unwrap()
}

fn jump(ui: &mut Ui, list: NodeId, y: f32) {
    assert!(ui.scroll_to(list, ScrollOptions { y: Some(y), behavior: ScrollBehavior::Instant, ..Default::default() }));
    ui.update(W, H);
}

#[test]
fn resize_entries_come_after_the_layout_with_the_size_of_each_box() {
    let mut ui = ui_of(r#"<box style="align-items: flex-start"><box id="a" style="width: 100; height: 40; padding: 10; border-width: 2; border-color: #000"/></box>"#);
    ui.set_pixel_scale(2.0);
    let a = id(&ui, "a");
    let content = resize_observer(&mut ui, ResizeBox::ContentBox);
    ui.observe(content, a).unwrap();
    // nothing before the layout
    assert!(ui.take_observer_entries().is_empty());
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.len(), 1, "the first entry comes whatever the size");
    assert_eq!((e[0].observer, e[0].node, e[0].kind), (content, a, ObserverKind::Resize));
    assert_eq!(e[0].border_box, (100.0, 40.0));
    assert_eq!(e[0].content_box, (76.0, 16.0));
    assert_eq!(e[0].device_pixel_content_box, (152.0, 32.0));
    // the same size: nothing
    ui.update(W, H);
    assert!(ui.take_observer_entries().is_empty());
    // the padding changes the content box only: a content-box observer
    // tells, a border-box observer does not
    let border = resize_observer(&mut ui, ResizeBox::BorderBox);
    ui.observe(border, a).unwrap();
    ui.update(W, H);
    assert_eq!(ui.take_observer_entries().len(), 1, "the first entry of the new observer");
    ui.set_style(a, "padding: 4").unwrap();
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.len(), 1);
    assert_eq!((e[0].observer, e[0].content_box), (content, (88.0, 28.0)));
    // display: none is a size of 0
    ui.set_style(a, "display: none").unwrap();
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| (e.observer, e.content_box)).collect::<Vec<_>>(), [(content, (0.0, 0.0)), (border, (0.0, 0.0))]);
}

#[test]
fn entries_of_a_frame_are_batched_by_observer_then_in_document_order() {
    let mut ui = ui_of(r#"<box style="flex-direction: column; align-items: flex-start"><box id="a" style="width: 100; height: 10"><box id="a1" style="width: 5; height: 5; flex-shrink: 0"/></box><box id="b" style="width: 10; height: 10"/></box>"#);
    let (a, a1, b) = (id(&ui, "a"), id(&ui, "a1"), id(&ui, "b"));
    let first = resize_observer(&mut ui, ResizeBox::BorderBox);
    let second = resize_observer(&mut ui, ResizeBox::BorderBox);
    // observed out of order
    for n in [b, a1, a] {
        ui.observe(second, n).unwrap();
        ui.observe(first, n).unwrap();
    }
    ui.update(W, H);
    let order: Vec<(ObserverId, NodeId)> = ui.take_observer_entries().iter().map(|e| (e.observer, e.node)).collect();
    assert_eq!(order, [(first, a), (first, a1), (first, b), (second, a), (second, a1), (second, b)]);
    // many changes in one frame: one entry per node, with the last size
    for w in [20, 30, 40] {
        ui.set_style(b, &format!("width: {w}")).unwrap();
        ui.set_style(a1, &format!("width: {w}")).unwrap();
    }
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| (e.observer, e.node, e.border_box.0)).collect::<Vec<_>>(), [(first, a1, 40.0), (first, b, 40.0), (second, a1, 40.0), (second, b, 40.0)]);
}

#[test]
fn an_idle_frame_does_no_observer_work_and_a_ui_without_observers_none_at_all() {
    let mut ui = ui_of(r#"<box style="flex-direction: column"><box id="a" style="height: 10"/></box>"#);
    ui.update(W, H);
    assert_eq!(ui.observer_stats(), ObserverStats::default());
    let a = id(&ui, "a");
    let r = resize_observer(&mut ui, ResizeBox::ContentBox);
    let i = intersection_observer(&mut ui, None, "", &[]);
    ui.observe(r, a).unwrap();
    ui.observe(i, a).unwrap();
    ui.update(W, H);
    assert_eq!(ui.take_observer_entries().len(), 2);
    let busy = ui.observer_stats();
    for _ in 0..10 {
        ui.update(W, H);
    }
    assert_eq!(ui.observer_stats(), busy, "idle frames: no pass, nothing measured");
    assert!(ui.take_observer_entries().is_empty());
    assert!(!ui.is_animating());
    // a change that moves nothing on screen (a color) costs one pass, no entry
    ui.set_style(a, "background-color: #f00").unwrap();
    ui.update(W, H);
    assert!(ui.take_observer_entries().is_empty());
}

#[test]
fn destroyed_nodes_stop_and_an_observer_ends_with_its_owner() {
    let mut ui = ui_of(r#"<box style="flex-direction: column"><box id="page"><box id="a" style="height: 10"/></box><box id="b" style="height: 10"/></box>"#);
    let (page, a, b) = (id(&ui, "page"), id(&ui, "a"), id(&ui, "b"));
    let r = ui.create_observer(&ObserverInfo { owner: Some(page), ..Default::default() }).unwrap();
    let other = resize_observer(&mut ui, ResizeBox::ContentBox);
    ui.observe(r, a).unwrap();
    ui.observe(other, a).unwrap();
    ui.observe(other, b).unwrap();
    ui.update(W, H);
    assert_eq!(ui.take_observer_entries().len(), 3);
    assert_eq!(ui.observer_stats().observed, 3);
    // a goes with its page, and with the page the first observer
    ui.destroy(page).unwrap();
    ui.update(W, H);
    assert!(!ui.observer_exists(r));
    assert!(ui.observer_exists(other));
    assert_eq!(ui.observer_stats().observed, 1);
    assert_eq!(ui.observe(r, b), Err(Error::InvalidArgument("the observer does not exist (it was destroyed, or its owner node went away)")));
    // the node that grows now is the one still observed
    ui.set_style(b, "height: 20").unwrap();
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| e.node).collect::<Vec<_>>(), [b]);
    // unobserve, disconnect, destroy
    assert!(ui.unobserve(other, b));
    assert!(!ui.unobserve(other, b));
    ui.set_style(b, "height: 30").unwrap();
    ui.update(W, H);
    assert!(ui.take_observer_entries().is_empty());
    assert!(ui.destroy_observer(other));
    assert!(!ui.destroy_observer(other));
    assert_eq!(ui.observer_stats(), ObserverStats { passes: ui.observer_stats().passes, checked: ui.observer_stats().checked, entries: 4, ..Default::default() });
}

/// The loop rule of the web: in a frame, a handler that changes the size
/// of a node at or above the one it watches is told in the next frame.
#[test]
fn the_loop_rule_holds_a_size_that_feeds_back_until_the_next_frame() {
    // the inner box fills the outer one; its handler makes the outer one wider
    let mut ui = ui_of(r#"<box style="align-items: flex-start"><box id="outer" width={100 + (n ?? 0)} style="height: 20"><box id="inner" style="flex-grow: 1" on-resize={n = (n ?? 0) + 1}/></box></box>"#);
    ui.update(W, H);
    assert_eq!(ui.data("n"), Some(&Value::Int(1)), "the first entry ran the handler; the size it made waits");
    assert!(ui.take_warnings().iter().any(|w| w.contains("ResizeObserver loop completed with undelivered notifications")));
    assert!(ui.is_animating(), "a frame is wanted for what waits");
    assert_eq!(ui.observer_stats().deferred, 1);
    ui.update(W, H);
    assert_eq!(ui.data("n"), Some(&Value::Int(2)), "one entry per frame, not a hang");
    ui.update(W, H);
    assert_eq!(ui.data("n"), Some(&Value::Int(3)));
    assert_eq!(ui.layout(id(&ui, "outer")).unwrap().rect.width, 103.0);

    // a change that goes down the tree is told in the same frame
    let mut ui = ui_of(r#"<box style="align-items: flex-start"><box id="a" on-resize={k = 1} style="width: 100; height: 30; align-items: flex-start"><box id="b" width={k == 1 ? 50 : 20} style="height: 10" on-resize={m = (m ?? 0) + 1}/></box></box>"#);
    ui.update(W, H);
    assert_eq!(ui.data("m"), Some(&Value::Int(2)), "b's first entry and the one for the width a's handler gave it");
    assert_eq!(ui.layout(id(&ui, "b")).unwrap().rect.width, 50.0);
    assert!(!ui.take_warnings().iter().any(|w| w.contains("loop")));
    assert!(!ui.is_animating());
}

/// A list of `n` rows of 20 px in a scroll container of 200 px.
fn long_list(n: usize, row_css: &str) -> (Ui, NodeId, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "flex-direction: column; width: 200; height: 200; overflow: scroll").unwrap();
    let rows: Vec<NodeId> = (0..n).map(|_| ui.add(Some(list), "box", &format!("height: 20; flex-shrink: 0; {row_css}")).unwrap()).collect();
    ui.update(W, H);
    (ui, list, rows)
}

fn in_view(entries: &[ObserverEntry]) -> Vec<(usize, bool)> {
    entries.iter().map(|e| (e.node.index().unwrap(), e.is_intersecting)).collect()
}

#[test]
fn intersection_thresholds_while_a_list_of_10000_rows_scrolls_look_only_near_the_view() {
    let (mut ui, list, rows) = long_list(10_000, "");
    let io = intersection_observer(&mut ui, Some(list), "", &[0.0, 1.0]);
    for &r in &rows {
        ui.observe(io, r).unwrap();
    }
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.len(), 10_000, "every node gets its first entry");
    let shown: Vec<NodeId> = e.iter().filter(|e| e.is_intersecting).map(|e| e.node).collect();
    // rows 0..9 show; row 10 touches the bottom edge (a box of no area that touches counts)
    assert_eq!(shown, rows[..11].to_vec());
    let full = e.iter().find(|e| e.node == rows[3]).unwrap();
    assert_eq!((full.ratio, full.bounding_rect, full.intersection_rect), (1.0, Rect::new(0.0, 60.0, 200.0, 20.0), Rect::new(0.0, 60.0, 200.0, 20.0)));
    assert_eq!(full.root_bounds, Rect::new(0.0, 0.0, 200.0, 200.0));

    // scroll half a row: the rows at the edges cross a threshold
    let before = ui.observer_stats();
    jump(&mut ui, list, 10.0);
    let e = ui.take_observer_entries();
    let crossed: Vec<(NodeId, f32)> = e.iter().map(|e| (e.node, e.ratio)).collect();
    // (row 10 was in view with 0 and is with 0.5: no threshold crossed)
    assert_eq!(crossed, [(rows[0], 0.5)]);
    let step = ui.observer_stats();
    assert!(step.checked - before.checked < 200, "a scroll frame measures the rows near the view, not 10,000: {}", step.checked - before.checked);
    assert!(step.groups_skipped - before.groups_skipped > 150, "the far groups cost one test each");

    // far down: the rows that showed leave, the new ones come
    jump(&mut ui, list, 100_000.0);
    let e = ui.take_observer_entries();
    let left = e.iter().filter(|e| !e.is_intersecting).count();
    let came: Vec<NodeId> = e.iter().filter(|e| e.is_intersecting).map(|e| e.node).collect();
    // the rows that touch the view [off, off + 200] (edges count)
    let off = ui.scroll_offset(list).1;
    let want: Vec<NodeId> = rows.iter().enumerate().filter(|(i, _)| *i as f32 * 20.0 <= off + 200.0 && *i as f32 * 20.0 + 20.0 >= off).map(|(_, &r)| r).collect();
    assert_eq!((left, came), (11, want));
    // a row that left is in a far group now: its entry still has its box
    // on screen (as on the web), not an empty one
    let gone = e.iter().find(|e| e.node == rows[3]).unwrap();
    assert_eq!(gone.bounding_rect, Rect::new(0.0, 60.0 - off, 200.0, 20.0));
    assert_eq!((gone.intersection_rect, gone.ratio), (Rect::default(), 0.0));
    let after = ui.observer_stats();
    assert!(after.checked - step.checked < 300, "{}", after.checked - step.checked);
    // idle: nothing
    ui.update(W, H);
    assert_eq!(ui.observer_stats(), after);
}

#[test]
fn a_root_margin_grows_the_view_of_the_root() {
    let (mut ui, list, rows) = long_list(50, "");
    let near = intersection_observer(&mut ui, Some(list), "0px 0px 100px 0px", &[]);
    let half = intersection_observer(&mut ui, Some(list), "0px 0px -50% 0px", &[]);
    for &r in &rows {
        ui.observe(near, r).unwrap();
        ui.observe(half, r).unwrap();
    }
    ui.update(W, H);
    let e = ui.take_observer_entries();
    let count = |o: ObserverId| e.iter().filter(|e| e.observer == o && e.is_intersecting).count();
    assert_eq!(count(near), 16, "rows 0 to 15: the view reaches 100 px below the list");
    assert_eq!(count(half), 6, "rows 0 to 5: the top half of the list (row 5 touches it)");
    assert_eq!(e.iter().find(|e| e.observer == near).unwrap().root_bounds, Rect::new(0.0, 0.0, 200.0, 300.0));
    // a margin that does not parse, a threshold out of range
    assert!(ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, root_margin: "10em", ..Default::default() }).is_err());
    assert!(ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, thresholds: &[1.5], ..Default::default() }).is_err());
}

#[test]
fn nested_scroll_containers_cut_the_view_and_the_window_is_the_default_root() {
    let mut ui = ui_of(
        r#"<box style="flex-direction: column">
            <box id="outer" style="flex-direction: column; width: 200; height: 200; overflow: scroll">
              <box style="height: 100; flex-shrink: 0"/>
              <box id="inner" style="flex-direction: column; height: 50; flex-shrink: 0; overflow: scroll">
                <box id="a" style="height: 40; flex-shrink: 0"/>
                <box id="b" style="height: 40; flex-shrink: 0"/>
              </box>
              <box style="height: 400; flex-shrink: 0"/>
            </box>
          </box>"#,
    );
    ui.update(W, H);
    let (outer, inner, a, b) = (id(&ui, "outer"), id(&ui, "inner"), id(&ui, "a"), id(&ui, "b"));
    let window = intersection_observer(&mut ui, None, "", &[]);
    let in_inner = intersection_observer(&mut ui, Some(inner), "", &[0.0, 1.0]);
    for n in [a, b] {
        ui.observe(window, n).unwrap();
        ui.observe(in_inner, n).unwrap();
    }
    ui.update(W, H);
    let e = ui.take_observer_entries();
    let of = |o: ObserverId, n: NodeId| *e.iter().find(|e| e.observer == o && e.node == n).unwrap();
    // b is in the window, but the inner list shows only 10 px of it
    let wb = of(window, b);
    assert!(wb.is_intersecting);
    assert_eq!((wb.intersection_rect, wb.ratio), (Rect::new(0.0, 140.0, 200.0, 10.0), 0.25));
    assert_eq!(of(in_inner, b).ratio, 0.25);
    // the outer list scrolls the inner one out of the window's view: the
    // window observer sees nothing, the inner one still sees its part
    jump(&mut ui, outer, 160.0);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| (e.observer, e.node, e.is_intersecting)).collect::<Vec<_>>(), [(window, a, false), (window, b, false)]);
    // the inner list scrolls: b shows fully in its root
    jump(&mut ui, outer, 0.0);
    jump(&mut ui, inner, 30.0);
    let e = ui.take_observer_entries();
    let ib = e.iter().find(|e| e.observer == in_inner && e.node == b).unwrap();
    assert_eq!(ib.ratio, 1.0);
}

#[test]
fn transforms_move_the_boxes_an_observer_sees() {
    let mut ui = ui_of(r#"<box style="flex-direction: column"><box id="a" style="width: 100; height: 100; flex-shrink: 0"/><box id="moved" style="width: 50; height: 50; flex-shrink: 0; transform: translateX(380px)"/></box>"#);
    ui.update(W, H);
    let (a, moved) = (id(&ui, "a"), id(&ui, "moved"));
    let io = intersection_observer(&mut ui, None, "", &[0.0, 0.5, 1.0]);
    ui.observe(io, a).unwrap();
    ui.observe(io, moved).unwrap();
    ui.update(W, H);
    let e = ui.take_observer_entries();
    let m = e.iter().find(|e| e.node == moved).unwrap();
    assert_eq!(m.bounding_rect, Rect::new(380.0, 100.0, 50.0, 50.0));
    assert_eq!((m.ratio, m.intersection_rect.width), (0.4, 20.0));
    // a transform above: scaled down to the corner, all of it shows
    let root = ui.context().root().unwrap();
    ui.set_style(root, "transform: scale(0.5); transform-origin: 0 0").unwrap();
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| (e.node, e.ratio)).collect::<Vec<_>>(), [(moved, 1.0)]);
    assert_eq!(e[0].bounding_rect, Rect::new(190.0, 50.0, 25.0, 25.0));
}

#[test]
fn rows_with_content_visibility_auto_are_observed_and_what_is_inside_a_skipped_row_is_not_in_view() {
    let (mut ui, list, rows) = long_list(2_000, "content-visibility: auto; contain-intrinsic-size: auto 20");
    let inner = ui.add(Some(rows[1_500]), "box", "height: 10").unwrap();
    ui.update(W, H);
    let io = intersection_observer(&mut ui, Some(list), "", &[]);
    for &r in &rows {
        ui.observe(io, r).unwrap();
    }
    ui.observe(io, inner).unwrap();
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().filter(|e| e.is_intersecting).count(), 11);
    assert!(!e.iter().find(|e| e.node == inner).unwrap().is_intersecting);
    // scrolled there: the row shows its inside, and the node inside is in view
    jump(&mut ui, list, 1_500.0 * 20.0);
    ui.update(W, H);
    let e = ui.take_observer_entries();
    assert!(e.iter().any(|e| e.node == inner && e.is_intersecting), "{:?}", in_view(&e));
    assert!(e.iter().any(|e| e.node == rows[1_500] && e.is_intersecting));
}

#[test]
fn markup_reads_the_view_and_the_size_through_bindings_and_actions() {
    let mut ui = ui_of(
        r#"<box style="flex-direction: column">
            <box id="list" style="flex-direction: column; width: 200; height: 100; overflow: scroll">
              <repeat each={rows} style="flex-direction: column">
                <box class="row" style="height: 40; flex-shrink: 0" in-view={bind item.seen} intersect-root="list">
                  <text>{item.seen ? "shown" : "-"}</text>
                </box>
              </repeat>
            </box>
            <box id="panel" style="align-items: flex-start" content-width={bind panel.width} on-resize="panel.resized">
              <box id="fill" style="width: 120; height: 10"/>
            </box>
            <box id="footer" style="height: 20" on-intersect="footer.seen" intersect-once/>
          </box>"#,
    );
    ui.set_list("rows", (0..6).map(|i| Row::new(i.to_string())).collect());
    ui.update(W, 400.0);
    // the signals have the values in the first frame, and the text that reads them too
    let seen: Vec<Value> = (0..6).map(|i| ui.data(&format!("rows.{i}.seen")).cloned().unwrap_or_default()).collect();
    assert_eq!(seen, [true, true, true, false, false, false].map(Value::Bool), "rows 0 to 2: row 2 is partly in view");
    let texts: Vec<String> = ui.select(".row text").unwrap().iter().map(|&t| ui.get(t, "text").unwrap().as_str().unwrap().to_string()).collect();
    assert_eq!(texts, ["shown", "shown", "shown", "-", "-", "-"]);
    assert_eq!(ui.data("panel.width"), Some(&Value::Float(W as f64)));
    let actions = ui.take_actions();
    let resized = actions.iter().find(|a| &*a.name == "panel.resized").unwrap();
    assert_eq!((resized.event, resized.dx), ("resize", W));
    let footer = actions.iter().find(|a| &*a.name == "footer.seen").unwrap();
    assert_eq!((footer.event, &footer.payload, footer.dx), ("intersect", &Value::Bool(true), 1.0));

    // scrolled: the rows follow; intersect-once let the footer go
    let list = id(&ui, "list");
    jump(&mut ui, list, 121.0);
    let seen: Vec<Value> = (0..6).map(|i| ui.data(&format!("rows.{i}.seen")).cloned().unwrap_or_default()).collect();
    assert_eq!(seen, [false, false, false, true, true, true].map(Value::Bool));
    let footer = id(&ui, "footer");
    ui.set_style(footer, "margin-top: 1000").unwrap();
    ui.update(W, 400.0);
    assert!(ui.take_actions().iter().all(|a| &*a.name != "footer.seen"), "seen once, not watched any more");
    assert_eq!(ui.get(footer, "in-view").unwrap(), Value::Bool(true));
    // the window gets narrower: the bound width follows in the same frame
    ui.update(300.0, 400.0);
    assert_eq!(ui.data("panel.width"), Some(&Value::Float(300.0)));
    assert!(ui.take_warnings().is_empty());
}

/// A 3x2 QOI image.
fn qoi() -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    f.extend_from_slice(&[0xFE, 9, 9, 9, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

#[test]
fn a_lazy_image_loads_when_it_comes_near_the_view() {
    let files = [("near.qoi", qoi()), ("far.qoi", qoi())];
    let files: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (*p, b.as_slice())).collect();
    let mut ui = crate::assets::tests::ui_with(&files);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                <box id="list" style="flex-direction: column; height: 200; overflow: scroll">
                  <image id="near" src="near.qoi" loading="lazy" on-load="loaded" style="width: 30; height: 30"/>
                  <box style="height: 3000; flex-shrink: 0"/>
                  <image id="far" src="far.qoi" loading="lazy" on-load="loaded" style="width: 30; height: 30"/>
                </box>
              </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let loaded = |ui: &mut Ui| -> Vec<String> {
        let mut names = Vec::new();
        let t = rf_util::time::Instant::now();
        while t.elapsed().as_secs_f32() < 0.5 {
            ui.update(W, H);
            names.extend(ui.take_actions().into_iter().filter(|a| a.event == "load").map(|a| a.payload.as_str().unwrap_or("").to_string()));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        names
    };
    assert_eq!(loaded(&mut ui), ["near.qoi"], "the far image waits");
    assert_eq!(ui.lazy_waiting(), 1);
    let list = id(&ui, "list");
    jump(&mut ui, list, 2_000.0); // within 1250 px of the far image: it is asked for
    assert_eq!(ui.lazy_waiting(), 0);
    // (the image cache decodes it when it comes near the screen)
    jump(&mut ui, list, 3_000.0);
    assert_eq!(loaded(&mut ui), ["far.qoi"]);
}

// region: observe-api
#[test]
fn observers_tell_when_a_node_comes_into_view_and_when_it_gets_another_size() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="list" style="flex-direction: column; height: 100; overflow: scroll">
                   <box id="a" style="height: 80; flex-shrink: 0"/>
                   <box id="b" style="height: 80; flex-shrink: 0"/>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let (list, a, b) = (ui.find("list").unwrap(), ui.find("a").unwrap(), ui.find("b").unwrap());
    // new IntersectionObserver(callback, { root: list, threshold: [0, 1] })
    let seen = ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, root: Some(list), thresholds: &[0.0, 1.0], ..Default::default() }).unwrap();
    // new ResizeObserver(callback), observed with { box: "border-box" }
    let sizes = ui.create_observer(&ObserverInfo { kind: ObserverKind::Resize, resize_box: ResizeBox::BorderBox, ..Default::default() }).unwrap();
    ui.observe(seen, a).unwrap();
    ui.observe(seen, b).unwrap();
    ui.observe(sizes, a).unwrap();

    // after the layout of a frame, before it is drawn: the first entries
    ui.update(300.0, 200.0);
    let e = ui.take_observer_entries();
    assert_eq!(e.len(), 3); // by observer, then in document order
    assert_eq!((e[0].node, e[0].is_intersecting, e[0].ratio), (a, true, 1.0));
    assert_eq!((e[1].node, e[1].is_intersecting, e[1].ratio), (b, true, 0.25)); // 20 of 80 px show
    assert_eq!((e[2].node, e[2].border_box), (a, (300.0, 80.0)));

    // scrolled to the end: a and b cross a threshold (1 down, 1 up)
    ui.scroll_to(list, ScrollOptions { y: Some(60.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.update(300.0, 200.0);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| (e.node, e.ratio)).collect::<Vec<_>>(), [(a, 0.25), (b, 1.0)]);

    // a frame where nothing moved: no entry, and no work
    let before = ui.observer_stats();
    ui.update(300.0, 200.0);
    assert!(ui.take_observer_entries().is_empty());
    assert_eq!(ui.observer_stats(), before);
}
// endregion

// region: observe-lazy
/// Posts that build their content when they come near the view, and keep
/// it (react-intersection-observer's `useInView({ triggerOnce, rootMargin })`).
#[test]
fn posts_build_their_content_when_they_come_near_the_view() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="feed" style="flex-direction: column; height: 200; overflow: scroll">
                   <repeat each={posts} style="flex-direction: column">
                     <box class="post" style="height: 100; flex-shrink: 0"
                          in-view={bind item.near} intersect-root="feed" intersect-margin="0px 0px 100px 0px" intersect-once>
                       <show when={item.near}>
                         <text class="body">{item.title}</text>
                       </show>
                     </box>
                   </repeat>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("posts", (0..1000).map(|i| Row::new(i.to_string()).with("title", format!("Post {i}"))).collect());
    ui.update(400.0, 300.0);
    // in view and up to 100 px below it: posts 0, 1, 2 and 3 (it touches the edge)
    let built = |ui: &Ui| ui.select(".body").unwrap().len();
    assert_eq!(built(&ui), 4);
    // scrolled down: posts 9 to 13 came near and build theirs, the others keep theirs
    let feed = ui.find("feed").unwrap();
    ui.scroll_to(feed, ScrollOptions { y: Some(1000.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.update(400.0, 300.0);
    assert_eq!(built(&ui), 9);
    assert_eq!(ui.data("posts.12.near"), Some(&Value::Bool(true)));
    assert_eq!(ui.data("posts.20.near"), Some(&Value::Bool(false)));
}
// endregion

// region: observe-measure
/// A card that changes its layout with its own width, as a container query
/// does (react-use-measure's `useMeasure`: a `ResizeObserver` in a hook).
#[test]
fn a_card_reads_its_own_width() {
    let mut ui = Ui::new();
    ui.set_stylesheet("app", ".card { flex-direction: column } .card.wide { flex-direction: row }").unwrap();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="card" content-width={bind card.width} class={card.width > 400 ? "card wide" : "card"}>
                   <text>{card.width > 400 ? "wide" : "narrow"}</text>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    // the width is in the signal in the first frame, and so is what follows from it
    ui.update(600.0, 300.0);
    assert_eq!(ui.data("card.width"), Some(&Value::Float(600.0)));
    let card = ui.find("card").unwrap();
    assert_eq!(ui.get(card, "class").unwrap().as_str(), Some("card wide"));
    ui.update(300.0, 300.0);
    assert_eq!(ui.get(card, "class").unwrap().as_str(), Some("card"));
    assert!(ui.take_warnings().is_empty());
}
// endregion

/// A screen that slides in (a route's `translateX(300%)` to 0 over 300 ms,
/// as an animation and as a transition): the intersection observers see
/// the boxes where the frame draws them, in each frame, as browsers do. A
/// box that moves into view only comes in: it never goes out and in again.
#[test]
fn intersections_follow_a_screen_that_slides_in() {
    let css = "@keyframes enter { from { transform: translateX(300%) } to { transform: none } }
        .screen { position: absolute; left: 0; top: 0; width: 400px; height: 300px; overflow: hidden }
        .slide { animation: enter 300ms linear }
        .glide { transition: transform 300ms linear }
        .list { width: 400px; height: 300px; overflow: scroll; flex-direction: column }
        .card { width: 100px; height: 100px; flex-shrink: 0; margin-bottom: 50px }";
    for how in ["slide", "glide"] {
        let markup = format!(r#"<box><style>{css}</style><box id="screen" class="{}"><box class="list"><box id="a" class="card"/><box id="b" class="card"/><box id="c" class="card"/><box id="d" class="card"/><box id="e" class="card"/></box></box></box>"#, if how == "slide" { "screen slide" } else { "screen glide" });
        let mut ui = ui_of(&markup);
        ui.set_time(0.0);
        let screen = id(&ui, "screen");
        if how == "glide" {
            ui.set_style(screen, "transform: translateX(300%)").unwrap();
        }
        ui.update(W, H);
        let near = intersection_observer(&mut ui, None, "300px", &[0.0]);
        let far = intersection_observer(&mut ui, None, "1250px", &[0.0]);
        let cards: Vec<NodeId> = ["a", "b", "c", "d", "e"].iter().map(|n| id(&ui, n)).collect();
        for &c in &cards {
            ui.observe(near, c).unwrap();
            ui.observe(far, c).unwrap();
        }
        ui.update(W, H);
        let mut state: std::collections::HashMap<(ObserverId, NodeId), bool> = std::collections::HashMap::new();
        let mut entered = None;
        let a = cards[0];
        let mut take = |ui: &mut Ui, frame: usize, x: Option<f32>| {
            for e in ui.take_observer_entries() {
                if (e.observer, e.node, e.is_intersecting) == (near, a, true) {
                    entered = Some(frame);
                }
                // (a box out of view may come without its rect: a group far
                // from the view is not measured)
                if let Some(x) = x.filter(|_| e.is_intersecting) {
                    assert!((e.bounding_rect.x - x).abs() < 1.0, "{how} frame {frame}: the box at {} where the frame draws it at {x}", e.bounding_rect.x);
                }
                let was = state.insert((e.observer, e.node), e.is_intersecting);
                assert!(!(was == Some(true) && !e.is_intersecting), "{how} frame {frame}: a box that slides into view went out of it");
            }
        };
        take(&mut ui, 0, Some(1200.0));
        if how == "glide" {
            ui.set_style(screen, "transform: none").unwrap();
        }
        // 120 frames a second, and some after the end
        for f in 0..48 {
            ui.set_time(f as f64 / 120.0);
            ui.update(W, H);
            let x = 1200.0 * (1.0 - (f as f32 / 120.0 / 0.3).min(1.0));
            take(&mut ui, f, Some(x));
        }
        // a comes within 300 px of the window when it is at 700 px: in frame 15
        assert_eq!(entered, Some(15), "{how}");
        // at the end the cards that show in the list are in (the list
        // clips the ones below it, as a scroll box does in browsers)
        for &c in &cards[..3] {
            assert_eq!((state.get(&(near, c)), state.get(&(far, c))), (Some(&true), Some(&true)), "{how}");
        }
        for &c in &cards[3..] {
            assert_eq!((state.get(&(near, c)), state.get(&(far, c))), (Some(&false), Some(&false)), "{how}");
        }
    }
}

/// What a frame with a change of paint in view costs the intersection
/// observers when many observed rows are not near the view: rows in a
/// closed `details` (shown parent, hidden rows), rows below the bottom of
/// a clip (in the group of rows that reaches into the view), and rows
/// with a `z-index` badge (lifted rows). Each row was measured in each
/// pass. Found by the guard against hidden work (hidden_work_tests.rs).
#[test]
fn rows_far_from_the_view_are_not_measured_in_a_frame_that_paints() {
    let html = |rows: &str| format!(r#"<!DOCTYPE html><link rel="preset" href="html"><html><body style="margin: 0"><div id="top" style="height: 40px">top</div><details><summary>More</summary>{rows}</details></body></html>"#);
    let clip = |rows: &str| format!(r#"<box style="flex-direction: column"><box id="top" style="height: 40; flex-shrink: 0"/><box style="height: 140; overflow: hidden; flex-direction: column; flex-shrink: 0">{rows}</box></box>"#);
    type Page<'a> = &'a dyn Fn(&str) -> String;
    let pages: [(&str, Page, &str); 3] = [
        ("in a closed details", &html, r#"<div class="obs" style="display: flex; height: 40px">row</div>"#),
        ("below a clip", &clip, r#"<box class="obs" style="height: 40; flex-shrink: 0"/>"#),
        ("lifted, below a clip", &clip, r#"<box class="obs" style="position: relative; height: 40; flex-shrink: 0"><box style="position: absolute; z-index: 1; width: 10; height: 10"/></box>"#),
    ];
    for (name, page, row) in pages {
        let checked = |n: usize| {
            let mut ui = ui_of(&page(&row.repeat(n)));
            let o = intersection_observer(&mut ui, None, "", &[0.0]);
            for r in ui.find_by_class("obs") {
                ui.observe(o, r).unwrap();
            }
            ui.update(W, H);
            ui.display_list();
            ui.take_observer_entries();
            let top = id(&ui, "top");
            let before = ui.observer_stats().checked;
            for k in 0..4 {
                ui.set_style(top, &format!("background-color: #{:02x}0000", 40 + k * 20)).unwrap();
                ui.update(W, H);
                ui.display_list();
            }
            ui.observer_stats().checked - before
        };
        let (few, many) = (checked(8), checked(200));
        assert!(many <= few, "{name}: four frames measured {few} nodes with 8 rows, {many} with 200");
    }
}

/// A frame measures the observed rows near the view, not every row, also
/// below a transform (2D, 3D, with perspective, one that moves) and in a
/// sticky or a fixed box. The walk for the rows near the view stopped
/// leaving rows out there, and the view inside such a box was not known:
/// every row was measured in each pass. Now the rows are tested where
/// they are in the window (`FrameState::sight_step`). What the observers
/// tell is what a pass that measures every row tells. Found by the guard
/// against hidden work (hidden_work_tests.rs).
#[test]
fn rows_below_a_transform_or_in_a_pinned_box_are_measured_only_near_the_view() {
    let wraps = [
        ("moved", "transform: translate(10px, 5px)"),
        ("turned", "transform: rotate(2deg); transform-origin: 0 0"),
        ("perspective", "transform: perspective(800px) rotateX(1deg); transform-origin: 50% 0"),
        ("preserve-3d", "transform-style: preserve-3d; transform: rotateY(3deg)"),
        ("moving", "animation: wob 2s linear infinite; transform-origin: 0 0"),
        ("sticky", "position: sticky; top: 0"),
        ("fixed", "position: fixed; left: 0; top: 40px; width: 300px; height: 300px; overflow: hidden"),
    ];
    let page = |wrap: &str, n: usize| {
        let rows: String = (0..n).map(|_| r#"<box class="obs" style="height: 40; flex-shrink: 0"/>"#).collect();
        format!(
            r#"<box id="doc" style="height: 100vh; overflow-y: auto; flex-direction: column; align-items: stretch"><style>@keyframes wob {{ from {{ transform: rotate(0deg) }} to {{ transform: rotate(2deg) }} }}</style><box id="top" style="height: 40; flex-shrink: 0"/><box style="flex-direction: column; flex-shrink: 0; align-items: stretch; {wrap}">{rows}</box><box style="height: 3000; flex-shrink: 0"/></box>"#
        )
    };
    // the frames: a change in view, then the document scrolls
    let run = |wrap: &str, n: usize, all: bool| {
        let mut ui = ui_of(&page(wrap, n));
        ui.set_time(0.0);
        ui.observers.measure_all = all;
        let o = intersection_observer(&mut ui, None, "", &[0.0, 0.5, 1.0]);
        let rows = ui.find_by_class("obs");
        for &r in &rows {
            ui.observe(o, r).unwrap();
        }
        ui.update(W, H);
        ui.display_list();
        let row = |n: NodeId| rows.iter().position(|r| *r == n).unwrap();
        let mut told: Vec<String> = ui.take_observer_entries().iter().map(|e| format!("first: row {} {} {:.3}", row(e.node), e.is_intersecting, e.ratio)).collect();
        let (top, doc) = (id(&ui, "top"), id(&ui, "doc"));
        let before = ui.observer_stats().checked;
        for k in 0..12 {
            ui.set_time(0.05 * (k + 1) as f64);
            if k < 4 {
                ui.set_style(top, &format!("background-color: #{:02x}0000", 40 + k * 20)).unwrap();
            } else {
                ui.set_scroll_offset(doc, 0.0, 37.0 * (k - 3) as f32);
            }
            ui.update(W, H);
            ui.display_list();
            told.extend(ui.take_observer_entries().iter().map(|e| format!("frame {k}: row {} {} {:.3}", row(e.node), e.is_intersecting, e.ratio)));
        }
        (ui.observer_stats().checked - before, told)
    };
    for (name, wrap) in wraps {
        let ((few, _), (many, told)) = (run(wrap, 30, false), run(wrap, 400, false));
        println!("{name}: twelve frames measured {few} rows of 30, and {many} of 400");
        // (a few more: with more rows another group of rows reaches into the view)
        assert!(many <= few + 8, "{name}: twelve frames measured {few} rows of 30, and {many} of 400");
        assert!(many < 400, "{name}: {many} rows measured in twelve frames");
        let (_, all) = run(wrap, 400, true);
        assert_eq!(told, all, "{name}: the entries differ from those of a pass that measures every row");
        assert!(told.iter().any(|t| t.contains("true")) && told.len() >= 400, "{name}: {told:?}");
    }
}
