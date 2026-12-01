//! `<show>` and `<repeat>` exist for the markup's logic only: selectors do
//! not see them. Their children count as children of the node above, as a
//! condition or a list of React adds no element.

use crate::*;

const PAGE: &str = r#"<link rel="preset" href="html">
<body style="margin: 0; display: flex; gap: 10px">
  <style>
    *, *::before, *::after { box-sizing: border-box }
    .col { width: 80px; height: 160px; display: flex; flex-direction: column; gap: 4px }
    .col > :first-child { margin-top: auto }
    .col > :last-child { margin-bottom: auto }
    .col div { height: 20px; background: red }
    .col > div + div { background: green }
    .col > div:nth-child(2) { opacity: 0.5 }
    .col > div:only-child { border-width: 1px }
    .list > span:nth-of-type(odd) { color: blue }
    .list > :first-child, .list > :last-child { padding-top: 2px }
    .list > .row ~ .row { padding-left: 3px }
    .list:has(> .row:last-child) { opacity: 0.9 }
  </style>
  <div class="col" id="c1"><div id="a1"></div><div id="b1"></div></div>
  <div class="col" id="c2"><div id="a2"></div><show when={on}><div id="b2"></div></show></div>
  <div class="col" id="c3"><div id="a3"></div><show when={off}><div id="b3"></div></show></div>
  <div class="list" id="l"><span class="row">head</span><repeat each={rows}><span class="row">{item.name}</span></repeat></div>
</body>"#;

fn rows(n: usize) -> Vec<Row> {
    (0..n).map(|i| Row::new(i.to_string()).with("name", format!("r{i}"))).collect()
}

fn build(on: bool, n: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("on", on);
    ui.set_data("off", false);
    ui.set_list("rows", rows(n));
    let root = ui.load_markup(PAGE).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn style(ui: &Ui, id: &str) -> rf_core::style::ComputedStyle {
    (*ui.layout(ui.find(id).unwrap()).unwrap().style).clone()
}

#[test]
fn show_is_invisible_to_selectors() {
    let ui = build(true, 2);
    // 1 and 2 are the same: two boxes in the middle, the second green
    for (a, b, c) in [("a1", "b1", "c1"), ("a2", "b2", "c2")] {
        let (ra, rb, rc) = (rect(&ui, a), rect(&ui, b), rect(&ui, c));
        assert_eq!(ra.1 - rc.1, 58.0, "{a}: (160 - 44) / 2 from the top");
        assert_eq!(rb.1, ra.1 + 24.0, "{b}");
        assert_eq!(style(&ui, b).paint.background, 0xFF00_8000, "{b} is green");
        assert_eq!(style(&ui, a).paint.background, 0xFFFF_0000, "{a} is red");
        assert_eq!(style(&ui, b).paint.opacity, 0.5, "{b} is the second child");
    }
    // 3: a show that is false adds nothing: one box in the middle
    let (ra, rc) = (rect(&ui, "a3"), rect(&ui, "c3"));
    assert_eq!(ra.1 - rc.1, 70.0);
    assert_eq!(style(&ui, "a3").layout.border.top, 1.0, "the only child");
}

#[test]
fn repeat_rows_are_siblings_of_the_nodes_around() {
    let ui = build(true, 3);
    let rows: Vec<NodeId> = ui.select(".row").unwrap();
    assert_eq!(rows.len(), 4);
    let colors: Vec<u32> = rows.iter().map(|&r| ui.layout(r).unwrap().style.text.color).collect();
    assert_eq!(colors[0], colors[2]);
    assert_ne!(colors[0], colors[1]);
    let pads: Vec<bool> = rows.iter().map(|&r| ui.layout(r).unwrap().style.layout.padding.left == rf_layout::Dimension::Px(3.0)).collect();
    assert_eq!(pads, [false, true, true, true]);
    assert_eq!(style(&ui, "l").paint.opacity, 0.9);
    // the repeat itself is no child for selectors: not the first, not the last
    let repeat = ui.context().tree().iter().find(|n| ui.context().atom_name(ui.context().registry().get(n.ty).unwrap().name).as_deref() == Some("repeat")).unwrap().id;
    assert_eq!(ui.layout(repeat).unwrap().style.layout.padding.top, rf_layout::Dimension::Px(0.0));
    let two = rf_layout::Dimension::Px(2.0);
    assert_eq!((ui.layout(rows[0]).unwrap().style.layout.padding.top, ui.layout(rows[3]).unwrap().style.layout.padding.top), (two, two));
}

/// The condition flips and the rows change: an update equals a new build.
#[test]
fn changes_of_show_and_repeat_equal_a_new_build() {
    let mut ui = build(true, 2);
    for (on, n) in [(false, 2), (true, 0), (false, 1), (true, 3), (true, 1)] {
        ui.set_data("on", on);
        ui.set_list("rows", rows(n));
        ui.update(400.0, 300.0);
        let fresh = build(on, n);
        assert_eq!(ui.dump_tree(), fresh.dump_tree(), "on = {on}, {n} rows");
        // the styles of the nodes in tree order
        let styles = |ui: &Ui| {
            let mut out = Vec::new();
            let mut todo = vec![ui.context().root().unwrap()];
            while let Some(n) = todo.pop() {
                out.push(ui.layout(n).map(|l| (*l.style).clone()));
                todo.extend(ui.context().node(n).unwrap().children.iter().rev());
            }
            out
        };
        assert!(styles(&ui) == styles(&fresh), "on = {on}, {n} rows: styles");
    }
}

/// One rule for `<repeat>` and `<show>`: with no class, id or style they
/// are no element (no box, selectors do not see them); with a class or an
/// id they are a real element, for the layout and for selectors.
/// (probes/repeat-container.rfml of a port)
const LISTS: &str = r#"<link rel="preset" href="html">
<body style="margin: 0">
  <style>
    .list { display: flex; flex-direction: column; gap: 6px; width: 120px }
    .list b { background: green }
    .list > i { background: red }
    .flag { display: flex; flex-direction: column }
    .flag > b { color: blue }
  </style>
  <repeat class="list" each={rows}><b class="b1">{item.name}</b><i class="i1">{item.name}</i></repeat>
  <div class="list"><repeat each={rows}><b class="b2">{item.name}</b><i class="i2">{item.name}</i></repeat></div>
  <div class="list"><repeat each={rows} style="display: contents"><b class="b3">{item.name}</b><i class="i3">{item.name}</i></repeat></div>
  <div class="list"><repeat each={rows} style="padding: 2px"><b class="b4">{item.name}</b><i class="i4">{item.name}</i></repeat></div>
  <div><show when={on} class="flag"><b class="b5">x</b><b class="b5">y</b></show></div>
</body>"#;

fn lists(on: bool, n: usize) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("on", on);
    ui.set_list("rows", rows(n));
    let root = ui.load_markup(LISTS).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    ui
}

/// x, y, width, height and background of the nodes `sel` selects.
fn boxes(ui: &Ui, sel: &str) -> Vec<(f32, f32, f32, f32, u32)> {
    let nodes = ui.select(sel).unwrap();
    nodes
        .iter()
        .map(|&n| {
            let l = ui.layout(n).unwrap();
            (l.rect.x, l.rect.y, l.rect.width, l.rect.height, l.style.paint.background)
        })
        .collect()
}

#[test]
fn a_repeat_with_a_class_is_an_element_and_a_bare_one_is_none() {
    let ui = lists(true, 3);
    let (green, red) = (0xFF00_8000, 0xFFFF_0000);
    // 1 (the repeat is the list), 2 (a bare repeat in the list) and 3
    // (display: contents, as 2): six rows in a column, b green, i red
    for (b, i) in [(".b1", ".i1"), (".b2", ".i2"), (".b3", ".i3")] {
        let (bs, is) = (boxes(&ui, b), boxes(&ui, i));
        assert_eq!((bs.len(), is.len()), (3, 3), "{b}");
        for k in 0..3 {
            assert_eq!((bs[k].4, is[k].4), (green, red), "{b} {k}: .list b and .list > i match");
            assert_eq!((bs[k].0, bs[k].2), (is[k].0, 120.0), "{b} {k}: one column, rows across it");
            assert_eq!(is[k].1, bs[k].1 + bs[k].3 + 6.0, "{b} {k}: the i under the b, with the gap of .list");
        }
    }
    // 4: a repeat with a style is a real element: the rows are its
    // children (`.list b` matches, `.list > i` does not)
    let (bs, is) = (boxes(&ui, ".b4"), boxes(&ui, ".i4"));
    assert_eq!(bs.iter().chain(&is).map(|b| b.4).collect::<Vec<_>>(), [green, green, green, 0, 0, 0]);
    // 5: a show with a class is an element: `.flag > b` matches, the column is its own
    let b5 = ui.select(".b5").unwrap();
    assert_eq!(b5.len(), 2);
    for &n in &b5 {
        assert_eq!(ui.layout(n).unwrap().style.text.color, 0xFF00_00FF);
    }
    assert!(ui.layout(b5[1]).unwrap().rect.y > ui.layout(b5[0]).unwrap().rect.y, "a column");
}

/// The rows change and the show flips: an update equals a new build.
#[test]
fn changes_of_lists_equal_a_new_build() {
    let mut ui = lists(true, 2);
    for (on, n) in [(false, 3), (true, 0), (true, 1), (false, 0), (true, 4)] {
        ui.set_data("on", on);
        ui.set_list("rows", rows(n));
        ui.update(400.0, 600.0);
        let fresh = lists(on, n);
        assert_eq!(ui.dump_tree(), fresh.dump_tree(), "on = {on}, {n} rows");
    }
}

/// The rows of a long repeat ask for their place among the children that
/// selectors see. The list of those children is made once per parent, not
/// once per row: the work to style n rows grows with n, not with n * n.
#[test]
fn a_long_repeat_is_walked_once() {
    let walked = |n: usize| {
        let before = crate::frame::seen_walked();
        let mut ui = build(true, n);
        // a restyle of every node, as a theme switch makes it
        ui.frame.invalidate_style();
        ui.update(400.0, 300.0);
        crate::frame::seen_walked() - before
    };
    let (small, large) = (walked(100), walked(800));
    assert!(large < small * 12, "8 times the rows walk about 8 times the children: {small} for 100 rows, {large} for 800");
    assert!(large < 800 * 40, "a few walks per row at most: {large} children walked for 800 rows");
}

/// The styles of all nodes in tree order, with the texts.
fn all_styles(ui: &Ui) -> Vec<(String, rf_core::style::ComputedStyle)> {
    let mut out = Vec::new();
    let mut todo = vec![ui.context().root().unwrap()];
    while let Some(n) = todo.pop() {
        let node = ui.context().node(n).unwrap();
        let text = node.get_set(rf_core::atoms::TEXT).and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(l) = ui.layout(n) {
            out.push((text, (*l.style).clone()));
        }
        todo.extend(node.children.iter().rev());
    }
    out
}

/// A row that comes at the end of a repeat styles the new row and the row
/// before it (`:last-child`), not the list: the rules that count from the
/// start (`:nth-of-type()`, `~`) see the rows before it as before. Rows
/// that come first, or go, give the styles of a UI made new.
#[test]
fn a_row_at_the_end_of_a_repeat_styles_no_other_row() {
    let n = 60;
    let mut ui = build(true, n);
    let more = |ui: &mut Ui, rows: Vec<Row>| {
        ui.set_list("rows", rows);
        ui.update(400.0, 300.0).styled
    };
    // at the end
    let styled = more(&mut ui, rows(n + 1));
    assert!(styled <= 12, "one new row: {styled} nodes styled");
    assert_eq!(all_styles(&ui), all_styles(&build(true, n + 1)));
    let styled = more(&mut ui, rows(n + 3));
    assert!(styled <= 20, "two new rows: {styled} nodes styled");
    assert_eq!(all_styles(&ui), all_styles(&build(true, n + 3)));
    // the last rows go
    more(&mut ui, rows(n));
    assert_eq!(all_styles(&ui), all_styles(&build(true, n)));
    // a new first row, and one in the middle
    let named = |keys: &[usize]| keys.iter().map(|i| Row::new(i.to_string()).with("name", format!("r{i}"))).collect::<Vec<Row>>();
    let mut keys: Vec<usize> = (0..n).collect();
    keys.insert(0, 1000);
    more(&mut ui, named(&keys));
    let fresh = |keys: &[usize]| {
        let mut ui = build(true, 0);
        ui.set_list("rows", named(keys));
        ui.update(400.0, 300.0);
        ui
    };
    assert_eq!(all_styles(&ui), all_styles(&fresh(&keys)), "a new first row");
    keys.insert(30, 1001);
    more(&mut ui, named(&keys));
    assert_eq!(all_styles(&ui), all_styles(&fresh(&keys)), "a new row in the middle");
    keys.remove(10);
    more(&mut ui, named(&keys));
    assert_eq!(all_styles(&ui), all_styles(&fresh(&keys)), "a row went");
}

/// The same for a plain list: `.z:nth-child(even)` in the sheets. A new
/// child at the end styles no other child, a child of another kind
/// (`.other`) is never styled for it, and a rule that counts from the end
/// (`:nth-last-child()`) styles the children before the change too.
#[test]
fn nth_child_rules_follow_the_change_of_a_child_list() {
    let css = |extra: &str| format!(".z {{ height: 4 }} .z:nth-child(even) {{ background-color: #ff0000 }} .other {{ height: 2 }} .z:first-of-type {{ border-width: 1 }} {extra}");
    let make = |extra: &str, kinds: &[&str]| {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("t", &css(extra)).unwrap();
        let root = ui.add(None, "box", "flex-direction: column").unwrap();
        ui.set_root(root).unwrap();
        for k in kinds {
            ui.add(Some(root), "box", &format!("class: {k}")).unwrap();
        }
        ui.update(400.0, 300.0);
        (ui, root)
    };
    for extra in ["", ".z:nth-last-child(3) { opacity: 0.5 }", ".z:last-of-type { opacity: 0.4 }", ".z:nth-child(3n) > .in { opacity: 0.3 }"] {
        let mut kinds: Vec<&str> = (0..40).map(|i| if i % 5 == 4 { "other" } else { "z" }).collect();
        let (mut ui, root) = make(extra, &kinds);
        let from_end = extra.contains("last");
        // a child at the end
        ui.add(Some(root), "box", "class: z").unwrap();
        kinds.push("z");
        let styled = ui.update(400.0, 300.0).styled;
        assert_eq!(all_styles(&ui), all_styles(&make(extra, &kinds).0), "{extra}: a child at the end");
        if !from_end {
            assert!(styled <= 3, "{extra}: a child at the end styled {styled} nodes");
        }
        // a child at the start: the `.z` children after it, not the `.other` ones
        let first = ui.add(None, "box", "class: z").unwrap();
        ui.insert_child(root, 0, first).unwrap();
        kinds.insert(0, "z");
        let styled = ui.update(400.0, 300.0).styled;
        assert_eq!(all_styles(&ui), all_styles(&make(extra, &kinds).0), "{extra}: a child at the start");
        let others = kinds.iter().filter(|k| **k == "other").count();
        assert!(styled <= kinds.len() - others + 2, "{extra}: a child at the start styled {styled} nodes of {}", kinds.len());
        // a child in the middle goes
        let gone = ui.context().node(root).unwrap().children[20];
        ui.destroy(gone).unwrap();
        kinds.remove(20);
        let styled = ui.update(400.0, 300.0).styled;
        assert_eq!(all_styles(&ui), all_styles(&make(extra, &kinds).0), "{extra}: a child went");
        if !from_end {
            assert!(styled <= kinds.len() - 20 + 2, "{extra}: a child in the middle went: {styled} nodes styled");
        }
    }
}
