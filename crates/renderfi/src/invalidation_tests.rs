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
    // a new first child: the label of the old first row, which the rule
    // reaches from it (not the row's subtree)
    let label = ui.context().node(rows[0]).unwrap().children[1];
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000);
    let first = ui.context_mut().create("tagged").unwrap();
    ui.insert_child(list, 0, first).unwrap();
    let (styled, _) = work(&mut ui);
    // the list, the new row, the old first row (its own style, not
    // matched again) and that label
    assert_eq!(styled, 4);
    assert_ne!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000);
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

fn padding(ui: &Ui, n: NodeId) -> rf_layout::Dimension {
    ui.layout(n).unwrap().style.layout.padding.top
}

#[test]
fn siblings_after_a_change_restyle_for_plus_and_tilde() {
    let (mut ui, _, rows) = ui(".on + .row { padding: 3 } .hot ~ .row .label { color: #ff0000 }");
    ui.add_class(rows[0], "on").unwrap();
    let (_, matched) = work(&mut ui);
    // the row after it (and nothing below the rows: `.row` is the subject)
    assert_eq!(matched, 2, "the row itself has no rule, the two after it can match");
    assert_eq!(padding(&ui, rows[1]), rf_layout::Dimension::Px(3.0));
    ui.add_class(rows[0], "hot").unwrap();
    // the labels in the rows after it
    let (_, matched) = work(&mut ui);
    assert_eq!(matched, 2);
    let label = ui.context().node(rows[2]).unwrap().children[1];
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000);
}

#[test]
fn has_restyles_the_nodes_above_whose_compound_fits() {
    let (mut ui, list, rows) = ui(".row:has(.on) { padding: 4 } .list:has(> .row.sel) { padding: 2 }");
    let label = ui.context().node(rows[1]).unwrap().children[1];
    ui.add_class(label, "on").unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, rows[1]), rf_layout::Dimension::Px(4.0));
    assert_eq!(padding(&ui, rows[0]), rf_layout::Dimension::Px(0.0));
    ui.add_class(rows[2], "sel").unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, list), rf_layout::Dimension::Px(2.0));
    // a new child can make `:has()` match too
    ui.remove_class(rows[2], "sel").unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, list), rf_layout::Dimension::Px(0.0));
    let row = ui.context_mut().create("tagged").unwrap();
    ui.set(row, "class", "row sel").unwrap();
    ui.append_child(list, row).unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, list), rf_layout::Dimension::Px(2.0));
}

#[test]
fn has_with_a_child_combinator_looks_at_the_parent_only() {
    let (mut ui, list, rows) = ui("#list:has(> .overlay:not(.hidden)) .label { color: #ff0000 } .label { color: #00ff00 }");
    let label = ui.context().node(rows[0]).unwrap().children[1];
    // a child list change deep inside: no `:has()` subject can see it
    let badge = ui.context().node(rows[0]).unwrap().children[2];
    let t = ui.context_mut().create("text").unwrap();
    ui.append_child(badge, t).unwrap();
    assert_eq!(work(&mut ui).1, 1, "the new node only");
    // a new overlay in the list: the list's labels (and the new node)
    let overlay = ui.context_mut().create("box").unwrap();
    ui.set(overlay, "class", "overlay").unwrap();
    ui.append_child(list, overlay).unwrap();
    assert_eq!(work(&mut ui).1, 4, "the new node and the 3 labels");
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000);
    // hiding it: the labels again, not the whole list
    ui.add_class(overlay, "hidden").unwrap();
    assert_eq!(work(&mut ui).1, 3, "the 3 labels");
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFF00_FF00);
    // a class change on a row (not a child that can match): nothing
    ui.add_class(rows[1], "other").unwrap();
    assert_eq!(work(&mut ui).1, 0);
}

#[test]
fn has_looks_at_what_the_new_and_the_removed_children_are() {
    let (mut ui, list, rows) = ui("#list:has(> .overlay:not(.hidden)) .label { color: #ff0000 } .label { color: #00ff00 }");
    let label = ui.context().node(rows[0]).unwrap().children[1];
    let red = |ui: &Ui| ui.layout(label).unwrap().style.text.color == 0xFFFF_0000;
    let add = |ui: &mut Ui, class: &str| {
        let n = ui.context_mut().create("box").unwrap();
        ui.set(n, "class", class).unwrap();
        ui.append_child(list, n).unwrap();
        n
    };
    // a child that cannot match `.overlay`: only the new node is styled
    let toast = add(&mut ui, "toast");
    assert_eq!(work(&mut ui).1, 1, "the new node only");
    // and nothing when it goes away
    ui.destroy(toast).unwrap();
    assert_eq!(work(&mut ui).1, 0);
    // an overlay comes: the labels; it goes: the labels again
    let overlay = add(&mut ui, "big overlay");
    assert_eq!(work(&mut ui).1, 4, "the new node and the 3 labels");
    assert!(red(&ui));
    ui.destroy(overlay).unwrap();
    assert_eq!(work(&mut ui).1, 3, "the 3 labels");
    assert!(!red(&ui));
    // an overlay that loses its class and is removed in the same frame
    let overlay = add(&mut ui, "overlay");
    work(&mut ui);
    assert!(red(&ui));
    ui.remove_class(overlay, "overlay").unwrap();
    ui.destroy(overlay).unwrap();
    work(&mut ui);
    assert!(!red(&ui));
    // an overlay inside a new child is no child of the list
    let wrap = add(&mut ui, "wrap");
    let inner = ui.context_mut().create("box").unwrap();
    ui.set(inner, "class", "overlay").unwrap();
    ui.append_child(wrap, inner).unwrap();
    assert_eq!(work(&mut ui).1, 2, "the two new nodes");
    assert!(!red(&ui));
    // moved up into the list, and away again
    ui.append_child(list, inner).unwrap();
    work(&mut ui);
    assert!(red(&ui));
    ui.append_child(wrap, inner).unwrap();
    work(&mut ui);
    assert!(!red(&ui));
}

#[test]
fn has_with_a_descendant_combinator_looks_below_the_changed_children() {
    let (mut ui, list, rows) = ui(".list:has(.deep) { padding: 2 } .row:has(> .badge > .mark) .label { color: #ff0000 }");
    // a subtree with a `.deep` inside comes and goes
    let wrap = ui.context_mut().create("box").unwrap();
    let inner = ui.context_mut().create("box").unwrap();
    ui.set(inner, "class", "deep").unwrap();
    ui.append_child(wrap, inner).unwrap();
    let badge = ui.context().node(rows[1]).unwrap().children[2];
    ui.append_child(badge, wrap).unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, list), rf_layout::Dimension::Px(2.0));
    ui.destroy(wrap).unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, list), rf_layout::Dimension::Px(0.0));
    // two levels below the subject: the row's label, not the others
    let label = |ui: &Ui, row: usize| ui.layout(ui.context().node(rows[row]).unwrap().children[1]).unwrap().style.text.color;
    let mark = ui.context_mut().create("box").unwrap();
    ui.set(mark, "class", "mark").unwrap();
    ui.append_child(badge, mark).unwrap();
    assert_eq!(work(&mut ui).1, 2, "the new node and the label of its row");
    assert!(label(&ui, 0) != 0xFFFF_0000 && label(&ui, 1) == 0xFFFF_0000);
    ui.destroy(mark).unwrap();
    assert_eq!(work(&mut ui).1, 1, "the label");
    assert!(label(&ui, 1) != 0xFFFF_0000);
    // a plain node there changes nothing
    let plain = ui.context_mut().create("box").unwrap();
    ui.append_child(badge, plain).unwrap();
    assert_eq!(work(&mut ui).1, 1, "the new node only");
}

#[test]
fn a_new_or_removed_node_restyles_the_siblings_after_it() {
    let (mut ui, list, rows) = ui(".hot + .row { padding: 5 } .row { padding: 1 }");
    let px = rf_layout::Dimension::Px;
    let add = |ui: &mut Ui, at: usize| {
        let n = ui.context_mut().create("box").unwrap();
        ui.set(n, "class", "hot").unwrap();
        ui.insert_child(list, at, n).unwrap();
        n
    };
    // before the second row: that row is right after it now
    let hot = add(&mut ui, 1);
    assert_eq!(work(&mut ui).1, 2, "the new node and the row after it");
    assert_eq!([padding(&ui, rows[0]), padding(&ui, rows[1]), padding(&ui, rows[2])], [px(1.0), px(5.0), px(1.0)]);
    // moved to the front: the first row is after it, the second no more
    ui.insert_child(list, 0, hot).unwrap();
    work(&mut ui);
    assert_eq!([padding(&ui, rows[0]), padding(&ui, rows[1]), padding(&ui, rows[2])], [px(5.0), px(1.0), px(1.0)]);
    // removed: the row after it
    ui.destroy(hot).unwrap();
    assert_eq!(work(&mut ui).1, 1, "the row that was after it");
    assert_eq!(padding(&ui, rows[0]), px(1.0));
    // at the end: nothing is after it
    add(&mut ui, 9);
    assert_eq!(work(&mut ui).1, 1, "the new node only");
}

#[test]
fn a_new_node_restyles_what_a_later_sibling_combinator_reaches() {
    let (mut ui, list, rows) = ui(".hot ~ .row .label { color: #ff0000 } .label { color: #00ff00 }");
    let color = |ui: &Ui, row: usize| ui.layout(ui.context().node(rows[row]).unwrap().children[1]).unwrap().style.text.color;
    let hot = ui.context_mut().create("box").unwrap();
    ui.set(hot, "class", "hot").unwrap();
    ui.insert_child(list, 1, hot).unwrap();
    assert_eq!(work(&mut ui).1, 3, "the new node and the labels of the 2 rows after it");
    assert_eq!([color(&ui, 0), color(&ui, 1), color(&ui, 2)], [0xFF00_FF00, 0xFFFF_0000, 0xFFFF_0000]);
    ui.destroy(hot).unwrap();
    assert_eq!(work(&mut ui).1, 2, "the 2 labels");
    assert_eq!(color(&ui, 2), 0xFF00_FF00);
}

#[test]
fn nth_child_restyles_every_child_when_the_list_changes() {
    let (mut ui, list, rows) = ui(".row:nth-child(2n) { padding: 3 }");
    assert_eq!(padding(&ui, rows[1]), rf_layout::Dimension::Px(3.0));
    let row = ui.context_mut().create("tagged").unwrap();
    ui.set(row, "class", "row").unwrap();
    ui.insert_child(list, 0, row).unwrap();
    work(&mut ui);
    // every row moved one place down
    let p: Vec<_> = rows.iter().map(|&r| padding(&ui, r)).collect();
    assert_eq!(p, [rf_layout::Dimension::Px(3.0), rf_layout::Dimension::Px(0.0), rf_layout::Dimension::Px(3.0)]);
}

#[test]
fn not_is_where_and_attribute_operators() {
    let (mut ui, _, rows) = ui(".row:not(.off) .label { color: #00ff00 } :is(.a, .b) > .cell { width: 7 } [kind^=sp] { padding: 5 }");
    ui.add_class(rows[0], "off").unwrap();
    let (_, matched) = work(&mut ui);
    assert_eq!(matched, 1, "the label of that row");
    ui.add_class(rows[1], "b").unwrap();
    let (_, matched) = work(&mut ui);
    assert_eq!(matched, 1, "the cell of that row");
    ui.set(rows[2], "kind", "spot").unwrap();
    work(&mut ui);
    assert_eq!(padding(&ui, rows[2]), rf_layout::Dimension::Px(5.0));
}

/// `:state(name)` is a word of the `states` attribute: a change restyles
/// what a rule with it reaches, like an attribute.
#[test]
fn a_custom_state_restyles_like_an_attribute() {
    let (mut ui, list, rows) = ui(".row:state(on) .label { color: #ff0000 } .label { color: #00ff00 }");
    ui.set_custom_state(rows[0], "on", true).unwrap();
    assert!(ui.custom_state(rows[0], "on"));
    // the row (its own style) and its label
    assert_eq!(work(&mut ui).0, 2);
    let label = ui.context().node(rows[0]).unwrap().children[1];
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000);
    ui.set_custom_state(rows[0], "on", false).unwrap();
    work(&mut ui);
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFF00_FF00);
    // another node: like an attribute, the change reaches the node and the
    // 3 labels below it, not the rows and the cells
    ui.set_custom_state(list, "other", true).unwrap();
    assert_eq!(work(&mut ui).0, 4);
    assert!(ui.take_warnings().is_empty());
}

/// `:open` follows `open` and `expanded`.
#[test]
fn open_follows_the_open_and_expanded_properties() {
    let (mut ui, _, rows) = ui(".row:open > .cell { width: 9 } .row:not(:open) > .cell { width: 3 }");
    let cell = ui.context().node(rows[0]).unwrap().children[0];
    assert_eq!(ui.layout(cell).unwrap().rect.width, 3.0);
    ui.set(rows[0], "expanded", "true").unwrap();
    work(&mut ui);
    assert_eq!(ui.layout(cell).unwrap().rect.width, 9.0);
    ui.set(rows[0], "expanded", "false").unwrap();
    work(&mut ui);
    assert_eq!(ui.layout(cell).unwrap().rect.width, 3.0);
}

/// `@scope (.list) to (.badge)`: a class that makes a node a limit
/// restyles what is below it.
#[test]
fn a_scope_limit_that_comes_and_goes() {
    let (mut ui, _, rows) = ui("@scope (.list) to (.stop) { text { color: #ff0000 } }");
    let badge = ui.context().node(rows[1]).unwrap().children[2];
    let inner = ui.context().node(badge).unwrap().children[0];
    let label = ui.context().node(rows[1]).unwrap().children[1];
    assert_eq!(ui.layout(inner).unwrap().style.text.color, 0xFFFF_0000);
    ui.add_class(badge, "stop").unwrap();
    work(&mut ui);
    assert_ne!(ui.layout(inner).unwrap().style.text.color, 0xFFFF_0000, "below the limit");
    assert_eq!(ui.layout(label).unwrap().style.text.color, 0xFFFF_0000, "beside it");
    ui.remove_class(badge, "stop").unwrap();
    work(&mut ui);
    assert_eq!(ui.layout(inner).unwrap().style.text.color, 0xFFFF_0000);
}

/// A page of the HTML preset with a drawer in a `<show>`: buttons with
/// spans and loose text, as a ported menu has them.
const DRAWER: &str = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><head><style>
html.open { overflow: hidden }
.row { display: flex; gap: 4px; width: 100% }
.main { display: flex; flex-direction: column }
.sub { font-size: 12px }
</style></head><body><div id="page"><p>Some <b>words</b> and <span>more</span>.</p></div>
<show when={open}><div class="sheet"><b>Menu</b> of the story
  <button class="row"><span class="lead">x</span><span class="main"><span class="label">Hide</span><span class="sub">You see <i>fewer</i> like it</span></span></button>
  <button class="row"><span class="lead">y</span><span class="main"><span class="label">More</span><span class="sub">Other things</span></span></button>
</div></show></body></html>"#;

#[test]
fn one_update_has_one_style_pass() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("open", false);
    let root = ui.load_markup(DRAWER).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui.update(400.0, 300.0);
    let html = ui.select("html").unwrap()[0];
    // The drawer opens, with a class on the root that takes the overflow
    // of `body` away. Nodes ask for their style once more while they are
    // styled (the body, the children of the buttons that are flex items
    // now, the loose text): all in the one pass of this update, with one
    // layout.
    let passes = ui.frame.style_passes;
    ui.set_class(html, "open", true).unwrap();
    ui.set_data("open", true);
    let s = ui.update(400.0, 300.0);
    assert!(s.styled > 10, "the drawer is styled: {}", s.styled);
    assert_eq!(ui.frame.style_passes - passes, 1, "one update, one style pass");
    // an update with nothing to do has none
    ui.update(400.0, 300.0);
    assert_eq!(ui.frame.style_passes - passes, 1);
    // and the result is the page made from nothing
    let mut fresh = Ui::with_threads(1);
    fresh.set_data("open", true);
    let root = fresh.load_markup(DRAWER).unwrap();
    fresh.set_root(root).unwrap();
    fresh.update(400.0, 300.0);
    let html = fresh.select("html").unwrap()[0];
    fresh.set_class(html, "open", true).unwrap();
    fresh.update(400.0, 300.0);
    assert_eq!(ui.dump_tree(), fresh.dump_tree());
}
