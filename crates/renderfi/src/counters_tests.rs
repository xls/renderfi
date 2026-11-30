//! CSS counters: `counter-reset`, `counter-increment`, `counter-set`,
//! `counter()` and `counters()` in `::before` and `::after`, and the list
//! markers of the HTML preset.

use crate::*;

/// A UI with `css` and a root box.
fn page(css: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    (ui, root)
}

/// The text of the `::before` node of `n` ("" when it has none).
fn before(ui: &Ui, n: NodeId) -> String {
    let ctx = ui.context();
    let first = ctx.node(n).unwrap().children.iter().copied().find(|&c| ui.is_generated(c));
    first.map(|c| ui.get(c, "text").unwrap().as_str().unwrap_or("").to_string()).unwrap_or_default()
}

fn befores(ui: &Ui, nodes: &[NodeId]) -> Vec<String> {
    nodes.iter().map(|&n| before(ui, n)).collect()
}

#[test]
fn counters_number_the_items_and_follow_the_tree() {
    let (mut ui, root) = page(
        ".list { counter-reset: item } .item { counter-increment: item } .item::before { content: counter(item) \". \" }",
    );
    let list = ui.add(Some(root), "box", "class: list").unwrap();
    let mut items: Vec<NodeId> = (0..3).map(|_| ui.add(Some(list), "text", "class: item").unwrap()).collect();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &items), ["1. ", "2. ", "3. "]);
    // a new first item: the numbers after it move on
    let first = ui.add(None, "text", "class: item").unwrap();
    ui.insert_child(list, 0, first).unwrap();
    items.insert(0, first);
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &items), ["1. ", "2. ", "3. ", "4. "]);
    // an item removed
    ui.destroy(items.remove(1)).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &items), ["1. ", "2. ", "3. "]);
    // a class change: the item no longer counts
    ui.set(items[0], "class", "other").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &items), ["", "1. ", "2. "]);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn counters_nest_and_take_styles() {
    let (mut ui, root) = page(
        ".l { counter-reset: s } .i { counter-increment: s }
         .i::before { content: counters(s, \".\") \" \" }
         .roman::before { content: counter(s, upper-roman) }
         .alpha::before { content: counter(s, lower-alpha) '|' counters(s, '-', decimal-leading-zero) }",
    );
    let l = ui.add(Some(root), "box", "class: l").unwrap();
    let a = ui.add(Some(l), "box", "class: i").unwrap();
    let inner = ui.add(Some(a), "box", "class: l").unwrap();
    let a1 = ui.add(Some(inner), "box", "class: i").unwrap();
    let a2 = ui.add(Some(inner), "box", "class: i alpha").unwrap();
    let b = ui.add(Some(l), "box", "class: i roman").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[a, a1, a2, b]), ["1 ", "1.1 ", "b|01-02", "II"]);
}

/// The scope of a `counter-reset` as in CSS Lists 3 (and in Chrome and
/// Firefox): the node, its children, and the nodes after it under the same
/// parent. A sub list that is a sibling of the entries keeps its counter
/// for the entry after it (2.3); a sub list inside a group with its entry,
/// like an `<ol>` in its `<li>`, does not (3). The showcase's counters
/// demo had the first form and showed 2.3 where it meant 3.
#[test]
fn a_reset_reaches_the_next_siblings_but_not_out_of_a_group() {
    let css = ".toc { counter-reset: s } .sub { counter-reset: s } .e { counter-increment: s }
               .e::before { content: counters(s, '.') }";
    // entry, entry, sub (entry, entry), entry
    let (mut ui, root) = page(css);
    let toc = ui.add(Some(root), "box", "class: toc").unwrap();
    let e1 = ui.add(Some(toc), "text", "class: e").unwrap();
    let e2 = ui.add(Some(toc), "text", "class: e").unwrap();
    let sub = ui.add(Some(toc), "box", "class: sub").unwrap();
    let s1 = ui.add(Some(sub), "text", "class: e").unwrap();
    let s2 = ui.add(Some(sub), "text", "class: e").unwrap();
    let e3 = ui.add(Some(toc), "text", "class: e").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[e1, e2, s1, s2, e3]), ["1", "2", "2.1", "2.2", "2.3"]);
    // entry, group (entry, sub (entry, entry)), group (entry)
    let (mut ui, root) = page(css);
    let toc = ui.add(Some(root), "box", "class: toc").unwrap();
    let e1 = ui.add(Some(toc), "text", "class: e").unwrap();
    let g = ui.add(Some(toc), "box", "class: g").unwrap();
    let e2 = ui.add(Some(g), "text", "class: e").unwrap();
    let sub = ui.add(Some(g), "box", "class: sub").unwrap();
    let s1 = ui.add(Some(sub), "text", "class: e").unwrap();
    let s2 = ui.add(Some(sub), "text", "class: e").unwrap();
    let g2 = ui.add(Some(toc), "box", "class: g").unwrap();
    let e3 = ui.add(Some(g2), "text", "class: e").unwrap();
    let sub2 = ui.add(Some(g2), "box", "class: sub").unwrap();
    let s3 = ui.add(Some(sub2), "text", "class: e").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[e1, e2, s1, s2, e3, s3]), ["1", "2", "2.1", "2.2", "3", "3.1"]);
}

#[test]
fn counter_set_reversed_and_increment_on_the_generated_node() {
    let (mut ui, root) = page(
        ".doc { counter-reset: h 4 n }
         h::before { counter-increment: h; content: counter(h) ':' counter(n) }
         .jump { counter-set: h 10 }
         .rev { counter-reset: reversed(r) } .r { counter-increment: r -1 } .r::before { content: counter(r) }",
    );
    ui.context_mut().add_type("h", "text", "", &[], Vec::new()).unwrap();
    let doc = ui.add(Some(root), "box", "class: doc").unwrap();
    let hs: Vec<NodeId> = ["", "jump", ""].iter().map(|c| ui.add(Some(doc), "h", &format!("class: {c}")).unwrap()).collect();
    let rev = ui.add(Some(root), "box", "class: rev").unwrap();
    let rs: Vec<NodeId> = (0..3).map(|_| ui.add(Some(rev), "box", "class: r").unwrap()).collect();
    ui.update(400.0, 300.0);
    // `counter-set` comes after the increment of its own node's ::before (the
    // ::before is a child: it counts after the node)
    assert_eq!(befores(&ui, &hs), ["5:0", "11:0", "12:0"]);
    assert_eq!(befores(&ui, &rs), ["3", "2", "1"], "a reversed counter starts at the number of items");
}

#[test]
fn a_change_far_away_does_not_restyle_the_items() {
    let (mut ui, root) = page(".list { counter-reset: item } .item { counter-increment: item } .item::before { content: counter(item) }");
    let list = ui.add(Some(root), "box", "class: list").unwrap();
    let items: Vec<NodeId> = (0..50).map(|_| ui.add(Some(list), "box", "class: item").unwrap()).collect();
    let other = ui.add(Some(root), "box", "").unwrap();
    for _ in 0..50 {
        ui.add(Some(other), "box", "").unwrap();
    }
    ui.update(400.0, 300.0);
    assert_eq!(before(&ui, items[49]), "50");
    // a new item at the start: no node is styled again but the new one
    // and its ::before; only the texts of the items change
    let first = ui.add(None, "box", "class: item").unwrap();
    ui.insert_child(list, 0, first).unwrap();
    let stats = ui.update(400.0, 300.0);
    assert_eq!(before(&ui, items[49]), "51");
    assert!(stats.styled < 20, "styled {}", stats.styled);
    // a change outside the counters: no walk, no new text
    ui.set(other, "width", 30.0).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(before(&ui, items[0]), "2");
}

#[test]
fn html_lists_count_with_list_item() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui
        .load_markup(
            "<div>
               <ol id='a' start='3'><li id='a1'>x</li><li id='a2'>y</li></ol>
               <ol id='b' reversed><li id='b1'>x</li><li id='b2'>y</li><li id='b3'>z</li></ol>
               <ol id='c'><li id='c1'>x</li><li id='c2' value='10'>y</li><li id='c3'>z</li></ol>
               <ol id='d' style='list-style-type: lower-roman'><li id='d1'>x</li><li id='d2'>y</li></ol>
               <ul><li id='u1'>x</li></ul>
             </div>",
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 800.0);
    let marker = |ui: &Ui, id: &str| {
        let li = ui.find(id).unwrap();
        let m = ui.context().node(li).unwrap().children[0];
        // (a marker ends with a space, as in browsers)
        ui.get(m, "text").unwrap().as_str().unwrap_or("").trim_end().to_string()
    };
    let all = |ui: &Ui, ids: &[&str]| ids.iter().map(|i| marker(ui, i)).collect::<Vec<_>>();
    assert_eq!(all(&ui, &["a1", "a2"]), ["3.", "4."]);
    assert_eq!(all(&ui, &["b1", "b2", "b3"]), ["3.", "2.", "1."]);
    assert_eq!(all(&ui, &["c1", "c2", "c3"]), ["1.", "10.", "11."]);
    assert_eq!(all(&ui, &["d1", "d2"]), ["i.", "ii."]);
    assert_eq!(marker(&ui, "u1"), "\u{2022}");
    // a sheet with counters of its own: an li::before reads list-item
    ui.set_stylesheet("app", "#a li::before { content: counter(list-item, upper-alpha) ')' }").unwrap();
    ui.update(600.0, 800.0);
    assert_eq!(before(&ui, ui.find("a2").unwrap()), "D)");
    // a new item at the start of b: it counts down from 4 now
    let b = ui.find("b").unwrap();
    let li = ui.add(None, "li", "").unwrap();
    ui.insert_child(b, 0, li).unwrap();
    ui.update(600.0, 800.0);
    assert_eq!(all(&ui, &["b1", "b2", "b3"]), ["3.", "2.", "1."]);
    let first = ui.context().node(li).unwrap().children[0];
    assert_eq!(ui.get(first, "text").unwrap(), Value::from("4. "));
}

#[test]
fn a_list_that_shows_again_counts_its_items() {
    // a hidden list does nothing to counters; shown again, its items count
    let css = ".hide { display: none } .all-u { all: unset; display: flex } .cnt { counter-reset: n } .cnt > * { counter-increment: n } .cnt > *::before { content: counter(n) }";
    let run = |full: bool| {
        let (mut ui, root) = page(css);
        let item = ui.add(Some(root), "box", "").unwrap();
        ui.set(root, "class", "hide cnt").unwrap();
        ui.update(400.0, 300.0);
        ui.set(root, "class", "hide cnt all-u").unwrap();
        if full {
            ui.frame.invalidate();
        }
        ui.update(400.0, 300.0);
        before(&ui, item)
    };
    assert_eq!(run(true), "1");
    assert_eq!(run(false), "1");
}
