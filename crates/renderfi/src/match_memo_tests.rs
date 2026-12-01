//! The match memo (match_memo.rs): alike nodes share the stable rules they
//! match, and nodes that differ in anything a selector can see do not.
//! (In tests every memo hit is also checked against a fresh match: see
//! `FrameState::cascade`.)

use crate::*;

const W: f32 = 400.0;
const H: f32 = 300.0;

/// A loaded and styled view of `markup` with the sheet `css`.
fn view(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.context_mut().add_type("tagged", "box", "", &[], vec![native::prop("kind", Kind::String, "")]).unwrap();
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    ui
}

fn children(ui: &Ui, id: &str) -> Vec<NodeId> {
    let n = ui.find(id).unwrap();
    ui.context().node(n).unwrap().children.clone()
}

fn color(ui: &Ui, node: NodeId) -> u32 {
    ui.layout(node).unwrap().style.text.color
}

/// `count` rows `<box class="row"><text class="label">i</text></box>`;
/// `more` gives row `i` more classes and attributes.
fn rows(count: usize, more: impl Fn(usize) -> (&'static str, &'static str)) -> String {
    let mut s = String::from(r#"<box><box id="list">"#);
    for i in 0..count {
        let (class, attrs) = more(i);
        s.push_str(&format!(r#"<box class="row {class}" {attrs}><text class="label">{i}</text></box>"#));
    }
    s.push_str("</box></box>");
    s
}

fn label(ui: &Ui, row: NodeId) -> NodeId {
    ui.context().node(row).unwrap().children[0]
}

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;

#[test]
fn alike_rows_share_and_get_the_same_style() {
    let mut ui = view(".row .label { color: #ff0000 }", &rows(50, |_| ("", "")));
    for r in children(&ui, "list") {
        assert_eq!(color(&ui, label(&ui, r)), RED);
    }
    // a full restyle: every row after the first takes its rules from the memo
    ui.set_stylesheet("main", ".row .label { color: #ff0000 } ").unwrap();
    let s = ui.update(W, H);
    assert!(s.memo_hits >= 2 * 49, "{} hits of {} matched", s.memo_hits, s.matched);
}

#[test]
fn nth_child_and_sibling_rules_are_matched_for_each_node() {
    let css = ".row:nth-child(odd) .label { color: #ff0000 } .row:nth-child(even) .label { color: #00ff00 } .row + .row { padding: 3 } .row:has(.label) { margin: 1 }";
    let ui = view(css, &rows(6, |_| ("", "")));
    for (i, r) in children(&ui, "list").into_iter().enumerate() {
        assert_eq!(color(&ui, label(&ui, r)), if i % 2 == 0 { RED } else { GREEN }, "row {i}");
        assert_eq!(ui.layout(r).unwrap().style.layout.padding.top == rf_layout::Dimension::Px(3.0), i > 0, "row {i}");
    }
}

#[test]
fn first_and_last_child_split_the_rows() {
    let ui = view(".row:first-child .label { color: #ff0000 } .row:last-child .label { color: #0000ff } .label { color: #00ff00 }", &rows(4, |_| ("", "")));
    let list = children(&ui, "list");
    let colors: Vec<u32> = list.iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [RED, GREEN, GREEN, BLUE]);
}

#[test]
fn attributes_a_selector_reads_split_the_rows() {
    let ui = view("[kind=a] .label { color: #ff0000 } tagged .label { color: #00ff00 }", r#"<box><box id="list"><tagged kind="a"><text class="label">a</text></tagged><tagged kind="b"><text class="label">b</text></tagged><tagged kind="a"><text class="label">c</text></tagged></box></box>"#);
    let colors: Vec<u32> = children(&ui, "list").iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [RED, GREEN, RED]);
}

#[test]
fn classes_no_rule_names_alone_still_count_above() {
    // `.x` and `.y` match nothing themselves: both rows have the same
    // rules and the same style, but their labels do not
    let ui = view(".x .label { color: #ff0000 } .y .label { color: #0000ff }", &rows(4, |i| (if i % 2 == 0 { "x" } else { "y" }, "")));
    let colors: Vec<u32> = children(&ui, "list").iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [RED, BLUE, RED, BLUE]);
}

#[test]
fn inline_style_and_set_values_stay_with_their_node() {
    let mut ui = view(".label { color: #ff0000 }", &rows(3, |i| ("", if i == 1 { r#"style="color: #0000ff""# } else { "" })));
    let list = children(&ui, "list");
    assert_eq!(color(&ui, list[1]), BLUE);
    assert_eq!(color(&ui, label(&ui, list[1])), RED);
    ui.set(label(&ui, list[2]), "color", Value::Color(GREEN)).unwrap();
    ui.update(W, H);
    let colors: Vec<u32> = list.iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [RED, RED, GREEN]);
}

#[test]
fn a_state_splits_the_rows_and_goes_away_again() {
    let mut ui = view(".row:hover .label { color: #ff0000 } .label { color: #00ff00 }", &rows(3, |_| ("", "")));
    let list = children(&ui, "list");
    let r = ui.layout(list[1]).unwrap().rect;
    ui.input(Input::PointerMove { x: r.x + r.width - 1.0, y: r.y + r.height / 2.0 });
    ui.update(W, H);
    let colors: Vec<u32> = list.iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [GREEN, RED, GREEN]);
    ui.input(Input::PointerLeave);
    ui.update(W, H);
    let colors: Vec<u32> = list.iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [GREEN, GREEN, GREEN]);
}

#[test]
fn a_changed_class_above_reaches_the_kept_result() {
    let mut ui = view(".on .label { color: #ff0000 } .label { color: #00ff00 }", &rows(3, |_| ("", "")));
    let list = children(&ui, "list");
    ui.add_class(list[2], "on").unwrap();
    ui.update(W, H);
    let colors: Vec<u32> = list.iter().map(|&r| color(&ui, label(&ui, r))).collect();
    assert_eq!(colors, [GREEN, GREEN, RED]);
    // a new row like the others: the memo's result for that chain is right
    let row = ui.context_mut().create("box").unwrap();
    ui.set(row, "class", "row on").unwrap();
    let text = ui.context_mut().create("text").unwrap();
    ui.set(text, "class", "label").unwrap();
    ui.append_child(row, text).unwrap();
    let parent = ui.find("list").unwrap();
    ui.append_child(parent, row).unwrap();
    ui.update(W, H);
    assert_eq!(color(&ui, text), RED);
}

#[test]
fn animations_stay_per_node() {
    let css = "@keyframes glow { from { opacity: 0.25 } to { opacity: 0.25 } } .row .label { color: #ff0000 } .row.lit .label { animation: glow 10s infinite }";
    let ui = view(css, &rows(3, |i| (if i == 1 { "lit" } else { "" }, "")));
    let list = children(&ui, "list");
    let opacity: Vec<f32> = list.iter().map(|&r| ui.layout(label(&ui, r)).unwrap().style.paint.opacity).collect();
    assert_eq!(opacity, [1.0, 0.25, 1.0]);
}

#[test]
fn component_instances_share_their_scoped_rules() {
    let mut ui = Ui::with_threads(1);
    ui.load_components(
        r#"<component name="chip" scoped props="label tone=''">
             <style scoped> :host { padding: 2 } .t { color: #ff0000 } :host(.warn) .t { color: #0000ff } </style>
             <text class="t">{label}</text>
           </component>"#,
    )
    .unwrap();
    ui.set_stylesheet("main", ".t { color: #00ff00 }").unwrap();
    let mut markup = String::from(r#"<box id="list">"#);
    for i in 0..20 {
        markup.push_str(&format!(r#"<chip label="{i}"{}/>"#, if i == 7 { r#" class="warn""# } else { "" }));
    }
    markup.push_str(r#"<text class="t">outside</text></box>"#);
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let list = children(&ui, "list");
    for (i, &chip) in list.iter().enumerate().take(20) {
        let inside = ui.context().node(chip).unwrap().children[0];
        assert_eq!(color(&ui, inside), if i == 7 { BLUE } else { RED }, "chip {i}");
    }
    // the page's rule, not the component's
    assert_eq!(color(&ui, list[20]), GREEN);
}

#[test]
fn alike_nodes_share_one_computed_style() {
    // row 2 has a style property of its own: it shares with nobody
    let ui = view(".row .label { color: #ff0000 }", &rows(4, |i| ("", if i == 2 { r#"style="padding: 3""# } else { "" })));
    let list = children(&ui, "list");
    let style = |n: NodeId| ui.layout(n).unwrap().style.clone();
    let same = |a: NodeId, b: NodeId| std::sync::Arc::ptr_eq(&style(a), &style(b));
    assert!(same(list[0], list[1]) && same(list[0], list[3]));
    assert!(!same(list[0], list[2]));
    assert_eq!(style(list[2]).layout.padding.top, rf_layout::Dimension::Px(3.0));
    // the labels differ in their text only, which is no style property
    assert!(same(label(&ui, list[0]), label(&ui, list[3])) && same(label(&ui, list[0]), label(&ui, list[2])));
}
