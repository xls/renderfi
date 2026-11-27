//! What each kind of change restyles: the node, the nodes below or beside
//! it that a rule can match, nothing more (`FrameStats::styled` and
//! `FrameStats::matched`). `incremental_tests` checks that the result is
//! the same as a full restyle.

use crate::*;

/// root > list > 3 rows (row) > cell, label (text.label), badge > text
fn ui(css: &str) -> (Ui, NodeId, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    ui.context_mut().add_type("tagged", "box", "", &[], vec![native::prop("kind", Kind::String, "")]).unwrap();
    ui.set_stylesheet("main", css).unwrap();
    let root = ui
        .load_markup(
            r#"<box><box id="list" class="list">
                <tagged class="row"><box class="cell"/><text class="label">a</text><box class="badge"><text>1</text></box></tagged>
                <tagged class="row"><box class="cell"/><text class="label">b</text><box class="badge"><text>2</text></box></tagged>
                <tagged class="row"><box class="cell"/><text class="label">c</text><box class="badge"><text>3</text></box></tagged>
            </box></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let list = ui.find("list").unwrap();
    let rows = ui.context().node(list).unwrap().children.clone();
    (ui, list, rows)
}

/// (styled, matched) of the next update.
fn work(ui: &mut Ui) -> (usize, usize) {
    let s = ui.update(400.0, 300.0);
    (s.styled, s.matched)
}

#[test]
fn a_class_in_the_subject_matches_the_node_only() {
    let (mut ui, list, _) = ui(".on { background-color: #102030 } .label { color: #ff0000 }");
    ui.add_class(list, "on").unwrap();
    assert_eq!(work(&mut ui), (1, 1));
    // a class no rule uses: the node gets a style, nothing is matched
    ui.add_class(list, "unused").unwrap();
    assert_eq!(work(&mut ui), (1, 0));
}

#[test]
fn a_class_above_matches_the_nodes_below_that_can_match() {
    let (mut ui, list, rows) = ui(".on .label { color: #ff0000 } .label { color: #00ff00 }");
    ui.add_class(list, "on").unwrap();
    // the list (its own style, no rule matches it differently) and the 3 labels
    assert_eq!(work(&mut ui), (4, 3));
    let label = ui.context().node(rows[0]).unwrap().children[1];
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000);
    ui.remove_class(list, "on").unwrap();
    assert_eq!(work(&mut ui), (4, 3));
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFF00_FF00);
}

#[test]
fn a_child_combinator_reaches_the_children_only() {
    let (mut ui, list, _) = ui(".on > .row { padding: 3 } .on > .row > .cell { width: 9 } .row .cell { height: 4 }");
    ui.add_class(list, "on").unwrap();
    // the list, its 3 rows (children) and the 3 cells (two levels down)
    assert_eq!(work(&mut ui), (7, 6));
}

#[test]
fn attributes_and_ids() {
    let (mut ui, _, rows) = ui("[kind=a] .label { color: #ff0000 } tagged[kind] { padding: 2 } #hot text { color: #0000ff }");
    ui.set(rows[1], "kind", "a").unwrap();
    // the row (`tagged[kind]`) and its label
    assert_eq!(work(&mut ui), (2, 2));
    ui.set(rows[1], "kind", "b").unwrap();
    assert_eq!(work(&mut ui), (2, 2));
    ui.set(rows[2], "id", "hot").unwrap();
    // the row and its two texts
    assert_eq!(work(&mut ui), (3, 2));
}

#[test]
fn a_state_restyles_where_a_rule_can_see_it() {
    let (mut ui, _, rows) = ui(".row:hover .label { color: #ff0000 } .cell:hover { color: #00ff00 }");
    let r = ui.layout(rows[0]).unwrap().rect;
    ui.input(Input::PointerMove { x: r.x + r.width - 1.0, y: r.y + r.height / 2.0 });
    let (styled, matched) = work(&mut ui);
    // the label of the hovered row (the root and the list are hovered too,
    // but no rule cares)
    assert_eq!(matched, 1, "styled {styled}");
    ui.input(Input::PointerLeave);
    assert_eq!(work(&mut ui).1, 1);
    // focus: no rule has :focus, nothing to do
    ui.focus(Some(rows[2]));
    assert_eq!(work(&mut ui), (0, 0));
}

#[test]
fn a_new_child_restyles_the_children_that_became_first_or_last() {
    let (mut ui, list, rows) = ui(".row:last-child { padding: 5 } .row:first-child .label { color: #ff0000 }");
    let row = ui.context_mut().create("tagged").unwrap();
    ui.set(row, "class", "row").unwrap();
    ui.append_child(list, row).unwrap();
    // the list, the new row, and the old last row (it is not last now)
    let (styled, _) = work(&mut ui);
    assert_eq!(styled, 3);
    assert_eq!(ui.layout(rows[2]).unwrap().style.layout.padding.top, rf_layout::Dimension::Px(0.0));
    // a new first child: the old first row's subtree too (its label)
    let first = ui.context_mut().create("tagged").unwrap();
    ui.insert_child(list, 0, first).unwrap();
    let (styled, _) = work(&mut ui);
    // the list, the new row, the old first row and its 3 children and 1 grandchild
    assert_eq!(styled, 7);
    assert_eq!(ui.layout(first).unwrap().style.layout.padding.top, rf_layout::Dimension::Px(0.0));
    // taking a row out: only the list, if no first or last child changed
    ui.destroy(rows[1]).unwrap();
    assert_eq!(work(&mut ui).0, 1);
}

#[test]
fn inherited_values_stop_where_they_stay_the_same() {
    let (mut ui, list, _) = ui(".on { background-color: #102030 } .warm { color: #ff8000 }");
    // a background is not inherited: the children keep their styles
    ui.add_class(list, "on").unwrap();
    assert_eq!(work(&mut ui).0, 1);
    // a color is: the whole subtree gets it (without matching again)
    ui.add_class(list, "warm").unwrap();
    assert_eq!(work(&mut ui), (16, 1));
}
