//! CSS `contain`, `content-visibility` and `contain-intrinsic-size`: what
//! they change in the layout and the picture, and what they save.

use crate::*;

const W: f32 = 400.0;
const H: f32 = 300.0;

fn new_ui(css: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    (ui, root)
}

fn boxed(ui: &mut Ui, parent: NodeId, class: &str) -> NodeId {
    let n = ui.add(Some(parent), "box", "").unwrap();
    ui.set(n, "class", class).unwrap();
    n
}

fn text(ui: &mut Ui, parent: NodeId, class: &str, text: &str) -> NodeId {
    let n = ui.add_text(parent, text, "").unwrap();
    ui.set(n, "class", class).unwrap();
    n
}

fn rect(ui: &Ui, n: NodeId) -> (f32, f32, f32, f32) {
    let r = ui.layout(n).expect("a box").rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn contain_size_takes_the_size_from_the_style_not_from_the_content() {
    let (mut ui, root) = new_ui(".holder { align-items: flex-start; flex-direction: column }
        .strict { contain: strict; padding: 4 }
        .sized { contain: size layout; contain-intrinsic-size: 120 40; padding: 4 }
        .wide { contain: inline-size; contain-intrinsic-size: 70 }
        .plain { padding: 4 }");
    let holder = boxed(&mut ui, root, "holder");
    let strict = boxed(&mut ui, holder, "strict");
    text(&mut ui, strict, "", "some text");
    let sized = boxed(&mut ui, holder, "sized");
    let label = text(&mut ui, sized, "", "some text");
    let wide = boxed(&mut ui, holder, "wide");
    text(&mut ui, wide, "", "some text");
    let plain = boxed(&mut ui, holder, "plain");
    text(&mut ui, plain, "", "some text");
    ui.update(W, H);
    assert_eq!(rect(&ui, strict).2, 8.0, "as wide as an empty box");
    assert_eq!(rect(&ui, strict).3, 8.0);
    assert_eq!((rect(&ui, sized).2, rect(&ui, sized).3), (128.0, 48.0), "the size contain-intrinsic-size gives, with the padding");
    assert_eq!(rect(&ui, wide).2, 70.0, "the width is contained");
    assert!(rect(&ui, wide).3 > 10.0, "the height is the text's");
    assert!(rect(&ui, plain).2 > 40.0);
    // `strict` and `paint` cut what is inside at the box
    assert!(ui.layout(strict).unwrap().style.paint.clip && !ui.layout(sized).unwrap().style.paint.clip);

    // a change inside a box with size and layout containment: that box alone
    for new in ["a much longer text than before", "x"] {
        ui.set(label, "text", new).unwrap();
        let st = ui.update(W, H);
        assert!(st.laid_out <= 2, "{} nodes laid out", st.laid_out);
        assert_eq!((rect(&ui, sized).2, rect(&ui, sized).3), (128.0, 48.0));
    }
}

#[test]
fn contain_layout_and_paint_hold_fixed_nodes_and_z_indexes() {
    let css = ".area { margin-top: 50; margin-left: 30; width: 200; height: 100; flex-shrink: 0 }
        .held { contain: layout }
        .pin { position: fixed; left: 10; top: 5; width: 20; height: 20 }
        .stack { position: relative; width: 200; height: 60; flex-shrink: 0 }
        .cut { contain: paint }
        .top { position: absolute; left: 0; top: 0; width: 100; height: 100; z-index: 10 }
        .after { position: absolute; left: 0; top: 0; width: 100; height: 100; z-index: 5 }";
    let (mut ui, root) = new_ui(css);
    let free = boxed(&mut ui, root, "area");
    let free_pin = boxed(&mut ui, free, "pin");
    let held = boxed(&mut ui, root, "area held");
    let held_pin = boxed(&mut ui, held, "pin");
    ui.update(W, H);
    assert_eq!(rect(&ui, free_pin), (10.0, 5.0, 20.0, 20.0), "a fixed node is placed against the window");
    let h = rect(&ui, held);
    assert_eq!(rect(&ui, held_pin), (h.0 + 10.0, h.1 + 5.0, 20.0, 20.0), "inside contain: layout it is placed against that box");
    // the containment goes: the node is placed against the window again
    ui.set(held, "class", "area").unwrap();
    ui.update(W, H);
    assert_eq!(rect(&ui, held_pin), (10.0, 5.0, 20.0, 20.0));

    // a z-index inside `contain: paint` counts inside only: the node after
    // the box, with a lower z-index, is above what is inside the box
    for (class, cut) in [("stack", false), ("stack cut", true)] {
        let (mut ui, root) = new_ui(css);
        let first = boxed(&mut ui, root, class);
        let inner = boxed(&mut ui, first, "top");
        let after = boxed(&mut ui, root, "after");
        ui.update(W, H);
        let hit = ui.hit_test(50.0, 30.0);
        assert_eq!(hit, Some(if cut { after } else { inner }), "contain: paint is {cut}");
        // and with it nothing inside is drawn or hit outside the box
        assert_eq!(ui.hit_test(50.0, 80.0), Some(if cut { after } else { inner }), "below the box, contain: paint is {cut}");
        ui.set_style(after, "display: none").unwrap();
        ui.update(W, H);
        assert_eq!(ui.hit_test(50.0, 80.0), if cut { Some(root) } else { Some(inner) }, "below the box, with nothing over it");
        assert_eq!(ui.layout(first).unwrap().style.paint.clip, cut);
    }
}

/// A list of rows with `content-visibility: auto` in a scroll container.
/// Each row has an icon, a label and a text field.
fn list(rows: usize, row_css: &str) -> (Ui, NodeId, Vec<NodeId>) {
    let css = format!(
        ".list {{ height: 300; overflow: scroll; flex-direction: column }}
         .row {{ flex-direction: row; gap: 4; padding: 2; flex-shrink: 0; {row_css} }}
         .icon {{ width: 12; height: 12 }}
         .name {{ flex-grow: 1; min-width: 0; white-space: nowrap; overflow: hidden }}"
    );
    let (mut ui, root) = new_ui(&css);
    let list = boxed(&mut ui, root, "list");
    let mut out = Vec::new();
    for i in 0..rows {
        let row = boxed(&mut ui, list, "row");
        boxed(&mut ui, row, "icon");
        text(&mut ui, row, "name", &format!("Row {i}"));
        ui.add(Some(row), "input", "width: 60").unwrap();
        out.push(row);
    }
    (ui, list, out)
}

fn kids(ui: &Ui, n: NodeId) -> Vec<NodeId> {
    ui.context().node(n).unwrap().children.clone()
}

#[test]
fn rows_out_of_view_are_not_laid_out() {
    let (mut ui, list, rows) = list(2000, "content-visibility: auto; contain-intrinsic-size: auto 20");
    let st = ui.update(W, H);
    let (all, shown) = ui.frame.skips.counts();
    assert_eq!(all, 2000);
    // the rows in the 300 pixels of the list, and a little more
    assert!((15..=40).contains(&shown), "{shown} rows show");
    // the nodes inside a row out of view are not styled either (as in a
    // browser): the root, the list, the rows and the inside of the rows that show
    assert_eq!(st.nodes, 2 + 2000 + 3 * shown, "{} nodes styled", st.nodes);
    // a row in view has its boxes, a row out of view has none inside
    for k in kids(&ui, rows[3]) {
        assert!(ui.layout(k).is_some(), "row 3 is in view");
    }
    for k in kids(&ui, rows[1000]) {
        assert!(ui.layout(k).is_none(), "row 1000 is out of view");
    }
    assert!(ui.layout(rows[1000]).is_some(), "the row itself has its box");
    // the row is as high as its content when that is known, else 20 + padding
    let shown_h = rect(&ui, rows[3]).3;
    assert_eq!(rect(&ui, rows[1000]).3, 24.0);
    assert!(shown_h > 16.0 && shown_h < 40.0);
    // the display list has the rows in view only
    let cmds = ui.display_list().total_len();
    assert!(cmds < 400, "{cmds} commands");

    // a text that changes in a row out of view: nothing is laid out
    let label = kids(&ui, rows[1000])[1];
    ui.set(label, "text", "changed out of view").unwrap();
    let st = ui.update(W, H);
    assert!(st.laid_out <= 1, "{} nodes laid out for a change in a skipped row", st.laid_out);
    assert!(ui.layout(label).is_none());

    // scroll there: the row shows in the same update, with the new text
    let top = rect(&ui, rows[1000]).1;
    ui.set_scroll_offset(list, 0.0, top - 100.0);
    let st = ui.update(W, H);
    assert!(st.laid_out > 0);
    let l = ui.layout(label).expect("row 1000 is in view now");
    assert!(l.text.as_ref().is_some_and(|t| t.width > 60.0), "the new text is laid out");
    for k in kids(&ui, rows[3]) {
        assert!(ui.layout(k).is_none(), "row 3 is far out of view now");
    }
    let (_, shown) = ui.frame.skips.counts();
    assert!((15..=45).contains(&shown), "{shown} rows show after the scroll");
    // row 3 keeps the height it had while it showed (`auto` in contain-intrinsic-size)
    assert_eq!(rect(&ui, rows[3]).3, shown_h);
    // an update with no change does nothing
    let st = ui.update(W, H);
    assert!(!st.relayout);
}

#[test]
fn the_focus_shows_a_row_and_hidden_never_shows() {
    let (mut ui, _, rows) = list(300, "content-visibility: auto; contain-intrinsic-size: 20");
    ui.update(W, H);
    let field = kids(&ui, rows[250])[2];
    assert!(ui.layout(field).is_none());
    ui.focus(Some(field));
    ui.update(W, H);
    assert!(ui.layout(field).is_some(), "the row with the focus shows");
    ui.focus(None);
    ui.update(W, H);
    assert!(ui.layout(field).is_none(), "and is skipped again without it");

    let (mut ui, list, rows) = list(30, "content-visibility: hidden; contain-intrinsic-size: 20 30");
    ui.update(W, H);
    assert_eq!(ui.frame.skips.counts(), (30, 0));
    assert_eq!(rect(&ui, rows[0]).3, 34.0, "the set size, with the padding");
    assert!(kids(&ui, rows[0]).iter().all(|&k| ui.layout(k).is_none()));
    // the property goes: the rows are laid out
    ui.set_stylesheet("more", ".row { content-visibility: visible }").unwrap();
    ui.update(W, H);
    assert!(ui.frame.skips.is_empty());
    assert!(kids(&ui, rows[0]).iter().all(|&k| ui.layout(k).is_some()));
    assert!(ui.layout(list).is_some());
}

/// What shows is laid out as it is without `content-visibility`: the boxes
/// of the rows in view and of what is inside them are the same in a list
/// whose rows have the size of their placeholder.
#[test]
fn the_rows_in_view_have_the_boxes_they_have_without_it() {
    let row = "height: 24";
    let (mut with, list_a, rows_a) = list(400, &format!("{row}; content-visibility: auto; contain-intrinsic-size: 20"));
    let (mut without, list_b, rows_b) = list(400, row);
    for scroll in [0.0, 37.0, 900.0, 4000.0, 8900.0, 120.0] {
        with.set_scroll_offset(list_a, 0.0, scroll);
        without.set_scroll_offset(list_b, 0.0, scroll);
        with.update(W, H);
        without.update(W, H);
        let mut seen = 0;
        for (a, b) in rows_a.iter().zip(&rows_b) {
            assert_eq!(rect(&with, *a), rect(&without, *b), "a row at scroll {scroll}");
            let top = rect(&with, *a).1 - scroll;
            if top > -24.0 && top < 300.0 {
                seen += 1;
                for (ka, kb) in kids(&with, *a).into_iter().zip(kids(&without, *b)) {
                    assert_eq!(rect(&with, ka), rect(&without, kb), "inside a row in view at scroll {scroll}");
                    assert_eq!(with.layout(ka).unwrap().text.as_ref().map(|t| t.width), without.layout(kb).unwrap().text.as_ref().map(|t| t.width));
                }
            }
        }
        assert!(seen >= 12, "{seen} rows in view");
        // the same node under the pointer
        for y in [10.0, 100.0, 250.0] {
            let (a, b) = (with.hit_test(50.0, y), without.hit_test(50.0, y));
            assert_eq!(a.map(|n| n.index()), b.map(|n| n.index()), "hit at {y}, scroll {scroll}");
        }
    }
}

/// A scroll step lays out the rows that come into view, not the list: a
/// row that shows or is skipped at the size it had ends the change.
#[test]
fn a_scroll_step_costs_the_rows_that_come_into_view() {
    let (mut ui, list, rows) = list(3000, "height: 24; content-visibility: auto; contain-intrinsic-size: 20");
    ui.update(W, H);
    let mut laid_out = 0;
    for k in 1..=40 {
        ui.set_scroll_offset(list, 0.0, k as f32 * 40.0);
        let st = ui.update(W, H);
        // (two rows come, two go: each row has three nodes inside)
        assert!(st.laid_out <= 24, "step {k}: {} nodes laid out", st.laid_out);
        laid_out += st.laid_out;
    }
    assert!(laid_out > 100, "the rows that came into view were laid out: {laid_out}");
    assert!(kids(&ui, rows[60]).iter().all(|&k| ui.layout(k).is_some()), "row 60 is in view after 1600 pixels");
    assert!(kids(&ui, rows[0]).iter().all(|&k| ui.layout(k).is_none()));
}

/// Random trees with `contain` of every kind: after random changes (new
/// and removed nodes, texts, classes, sizes) the incremental update gives
/// the styles, boxes and pictures of an update that starts over.
/// `RF_SEED` and `RF_CASES` run other cases.
#[test]
fn contain_matches_a_full_update() {
    const CSS: &str = ".c-layout { contain: layout } .c-paint { contain: paint } .c-size { contain: size } .c-strict { contain: strict }
        .c-content { contain: content } .c-inline { contain: inline-size layout; contain-intrinsic-size: 40 30 } .c-sized { contain: size; contain-intrinsic-size: 50 20 }
        .row { flex-direction: row; align-items: baseline; gap: 2 } .col { flex-direction: column } .block { display: block; margin: 4 2 }
        .wrap { flex-wrap: wrap } .fixed { width: 90; height: 40 } .wide { width: 150% } .grow { flex-grow: 1 } .pad { padding: 3 }
        .scroll { overflow: scroll; height: 70 } .pin { position: fixed; left: 5; top: 7; width: 12; height: 12 } .abs { position: absolute; right: 2; bottom: 2 }
        .z { z-index: 2; background-color: #335577 } .cq { container-type: inline-size } text { font-size: 12 } .big { font-size: 20 }";
    const CLASSES: &[&str] = &["c-layout", "c-paint", "c-size", "c-strict", "c-content", "c-inline", "c-sized", "row", "col", "block", "wrap", "fixed", "wide", "grow", "pad", "scroll", "pin", "abs", "z", "cq", "big"];
    const WORDS: &[&str] = &["", "a", "two words", "a longer line of text that wraps in a narrow box", "0123"];
    let mut r = rf_util::Rng::new(rf_util::env::number("RF_SEED").unwrap_or(0xC0A7_A1A5_0000_0001));
    let cases: u64 = rf_util::env::number("RF_CASES").unwrap_or(120);
    let mut contained = 0;
    for case in 0..cases {
        let new = || {
            let (ui, root) = new_ui(CSS);
            (ui, root)
        };
        let ((mut inc, root), (mut full, _)) = (new(), new());
        let mut nodes = vec![root];
        for round in 0..60 {
            for _ in 0..1 + r.below(3) {
                let n = *r.pick(&nodes);
                // (the same change in both: the node ids are the same)
                match r.below(8) {
                    0 | 1 => {
                        let class = r.pick(CLASSES);
                        let made: Vec<NodeId> = [&mut inc, &mut full].into_iter().map(|ui| boxed(ui, n, class)).collect();
                        assert_eq!(made[0], made[1]);
                        nodes.push(made[0]);
                    }
                    2 => {
                        let word = r.pick(WORDS);
                        let made: Vec<NodeId> = [&mut inc, &mut full].into_iter().map(|ui| text(ui, n, "", word)).collect();
                        nodes.push(made[0]);
                    }
                    3 | 4 => {
                        let class = format!("{} {}", r.pick(CLASSES), r.pick(CLASSES));
                        for ui in [&mut inc, &mut full] {
                            ui.set(n, "class", class.as_str()).unwrap();
                        }
                    }
                    5 | 6 => {
                        let word = r.pick(WORDS);
                        for ui in [&mut inc, &mut full] {
                            // (a box has no text: the same error in both)
                            let _ = ui.set(n, "text", *word);
                        }
                    }
                    _ if n != root => {
                        for ui in [&mut inc, &mut full] {
                            ui.destroy(n).unwrap();
                        }
                        nodes.retain(|&k| inc.context().node(k).is_some());
                    }
                    _ => {}
                }
            }
            inc.update(W, H);
            full.frame.invalidate();
            full.update(W, H);
            crate::incremental_tests::assert_same(&mut inc, &mut full, &format!("case {case}, round {round}"));
            contained += nodes.iter().filter(|&&n| inc.layout(n).is_some_and(|l| l.style.layout.contain != 0)).count();
        }
    }
    assert!(contained > 20 * cases as usize, "{contained} boxes with containment");
}

/// An animation inside skipped content sleeps: it does not keep the UI
/// animating. It runs again when its row shows.
#[test]
fn an_animation_in_a_skipped_row_sleeps() {
    let (mut ui, list, rows) = list(300, "height: 24; content-visibility: auto; contain-intrinsic-size: 20");
    ui.set_time(0.0);
    ui.set_stylesheet("spin", "@keyframes blink { from { opacity: 0.2 } to { opacity: 1 } } .blink { animation: blink 1s linear infinite }").unwrap();
    let icon = kids(&ui, rows[200])[0];
    ui.set(icon, "class", "icon blink").unwrap();
    ui.update(W, H);
    ui.set_time(0.1);
    ui.update(W, H);
    assert!(ui.layout(icon).is_none(), "row 200 is out of view");
    // (what is inside a row out of view is not styled: the animation has not started)
    assert!(ui.frame.never_styled(icon) && !ui.is_animating(), "the animation waits");
    assert!(!ui.can_be_seen(icon));
    // the row comes into view: the animation runs
    let top = rect(&ui, rows[200]).1;
    ui.set_scroll_offset(list, 0.0, top - 50.0);
    ui.update(W, H);
    ui.set_time(0.2);
    ui.update(W, H);
    assert!(ui.layout(icon).is_some() && !ui.frame.is_asleep(icon) && ui.is_animating());
    // out of view again: it keeps its style, and its animation sleeps
    ui.set_scroll_offset(list, 0.0, 0.0);
    ui.update(W, H);
    ui.set_time(0.3);
    ui.update(W, H);
    assert!(ui.layout(icon).is_none(), "row 200 is out of view again");
    assert!(ui.frame.is_asleep(icon) && !ui.is_animating(), "the animation sleeps");
}
