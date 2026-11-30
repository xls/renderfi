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

/// The pieces of the `::before` node of `n`: (type, text or src).
fn before_pieces(ui: &Ui, n: NodeId) -> Vec<(String, String)> {
    let ctx = ui.context();
    let Some(g) = ctx.node(n).unwrap().children.iter().copied().find(|&c| ui.is_generated(c)) else { return Vec::new() };
    let ty = |c: NodeId| ctx.registry().get(ctx.node(c).unwrap().ty).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
    let get = |c: NodeId, p: &str| ui.get(c, p).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let what = |c: NodeId| match ty(c).as_str() {
        "image" => get(c, "src"),
        "box" => get(c, "background-image"),
        _ => get(c, "text"),
    };
    ctx.node(g).unwrap().children.iter().map(|&c| (ty(c), what(c))).collect()
}

/// The text of the `::after` node of `n`.
fn after(ui: &Ui, n: NodeId) -> String {
    let ctx = ui.context();
    let last = ctx.node(n).unwrap().children.iter().rev().copied().find(|&c| ui.is_generated(c));
    last.map(|c| ui.get(c, "text").unwrap().as_str().unwrap_or("").to_string()).unwrap_or_default()
}

/// `open-quote` and `close-quote` nest by their order in the tree, with
/// the pairs of `quotes`; `auto` takes the marks of the language.
#[test]
fn quotes_nest_in_tree_order() {
    let (mut ui, root) = page(
        ".q::before { content: open-quote } .q::after { content: close-quote }
         .plain { quotes: '<' '>' '(' ')' }
         .none { quotes: none }
         .skip::before { content: no-open-quote }",
    );
    let outer = ui.add(Some(root), "box", "class: q plain").unwrap();
    let inner = ui.add(Some(outer), "box", "class: q").unwrap();
    let deeper = ui.add(Some(inner), "box", "class: q").unwrap();
    let next = ui.add(Some(root), "box", "class: q plain").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[outer, inner, deeper, next]), ["<", "(", "(", "<"], "deeper than the pairs: the last pair");
    assert_eq!([after(&ui, deeper), after(&ui, inner), after(&ui, outer)], [")", ")", ">"]);
    // a node that stops quoting: the depths after it follow
    ui.set(outer, "class", "plain").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[inner, deeper, next]), ["<", "(", "<"]);
    // `no-open-quote` counts without a mark; `quotes: none` shows none
    ui.set(outer, "class", "skip plain").unwrap();
    ui.set(next, "class", "q none").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[outer, inner, deeper, next]), ["", "(", "(", ""]);
    // `auto`: the marks of `lang`
    let (mut ui, root) = page(".q::before { content: open-quote } .q::after { content: close-quote }");
    let de = ui.add(Some(root), "box", "class: q").unwrap();
    ui.set(de, "lang", "de").unwrap();
    let en = ui.add(Some(root), "box", "class: q").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(befores(&ui, &[de, en]), ["\u{201E}", "\u{201C}"]);
    assert_eq!(after(&ui, de), "\u{201C}");
    assert!(ui.take_warnings().is_empty());
}

/// `url()` and gradients in `content` make pieces: a span per text, an
/// image per picture, a box with the gradient (300 x 150) per gradient.
#[test]
fn pictures_in_content() {
    let (mut ui, root) = page(".icon::before { content: url(dot) } .mix::before { content: 'a' url(dot) 'b' } .grad::before { content: linear-gradient(red, blue) } .text::before { content: 'x' }");
    ui.set_image("dot", 8, 6, vec![0xFF00_FF00; 48]);
    let icon = ui.add(Some(root), "box", "class: icon").unwrap();
    let mix = ui.add(Some(root), "text", "class: mix").unwrap();
    let grad = ui.add(Some(root), "box", "class: grad").unwrap();
    ui.update(400.0, 600.0);
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(before_pieces(&ui, icon), [s("image", "dot")]);
    assert_eq!(before_pieces(&ui, mix), [s("span", "a"), s("image", "dot"), s("span", "b")]);
    assert_eq!(before_pieces(&ui, grad), [s("box", "linear-gradient(red, blue)")]);
    let first_child = |ui: &Ui, n: NodeId| ui.context().node(n).unwrap().children[0];
    let picture = first_child(&ui, first_child(&ui, grad));
    let r = ui.layout(picture).unwrap().rect;
    assert_eq!((r.width, r.height), (300.0, 150.0));
    let img = first_child(&ui, first_child(&ui, icon));
    let r = ui.layout(img).unwrap().rect;
    assert_eq!((r.width, r.height), (8.0, 6.0));
    // back to text: the pieces go
    ui.set(mix, "class", "text").unwrap();
    ui.update(400.0, 600.0);
    assert_eq!(before_pieces(&ui, mix), []);
    assert_eq!(before(&ui, mix), "x");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

/// The text after `/` is what screen readers say; an empty one hides the
/// generated node from them.
#[test]
fn the_alternative_text_of_content() {
    let (mut ui, root) = page(".star::before { content: '\\2605' / 'Favorite' } .deco::before { content: '\\2022' / '' } .plain::before { content: '>' }");
    let star = ui.add(Some(root), "box", "class: star").unwrap();
    let deco = ui.add(Some(root), "box", "class: deco").unwrap();
    let plain = ui.add(Some(root), "box", "class: plain").unwrap();
    for n in [star, deco, plain] {
        let t = ui.add(Some(n), "text", "").unwrap();
        ui.set(t, "text", "item").unwrap();
    }
    ui.update(400.0, 300.0);
    assert_eq!(before(&ui, star), "\u{2605}", "the content shows");
    assert_eq!(ui.text_content(star), "Favorite item");
    assert_eq!(ui.text_content(deco), "item");
    assert_eq!(ui.text_content(plain), "> item");
    let dump = ui.dump_accessibility();
    assert!(dump.contains("\"Favorite\""), "{dump}");
    assert!(!dump.contains('\u{2022}'), "{dump}");
}

/// `@counter-style` rules and `symbols()` in `list-style-type`,
/// `counter()` and `counters()`; `::marker { content }` takes the place of
/// the marker.
#[test]
fn counter_styles_in_markers_and_content() {
    let (mut ui, root) = page(
        "@counter-style stars { system: symbolic; symbols: '*'; suffix: ' ' }
         @counter-style paren { system: extends decimal; prefix: '('; suffix: ') ' }
         .list { display: block; padding-left: 40px; list-style-type: paren; counter-reset: list-item }
         .item { display: list-item }
         .s { list-style-type: stars }
         .sym { list-style-type: symbols(cyclic 'x' 'y') }
         .own::marker { content: counter(list-item, upper-roman) ' - ' }
         .gone::marker { content: none }
         .item::after { content: counter(list-item, stars) }",
    );
    let list = ui.add(Some(root), "box", "class: list").unwrap();
    let items: Vec<NodeId> = ["item", "item s", "item s", "item sym", "item own", "item gone"].iter().map(|c| ui.add(Some(list), "text", &format!("class: {c}")).unwrap()).collect();
    ui.update(400.0, 300.0);
    let marker = |ui: &Ui, li: NodeId| ui.find_marker(li).map(|m| ui.get(m, "text").unwrap().as_str().unwrap_or("").to_string());
    let markers: Vec<Option<String>> = items.iter().map(|&n| marker(&ui, n)).collect();
    let want = [Some("(1) "), Some("** "), Some("*** "), Some("y "), Some("V - "), Some("")];
    assert_eq!(markers, want.map(|w| w.map(str::to_string)));
    let gone = ui.find_marker(items[5]).unwrap();
    assert_eq!(ui.layout(gone).unwrap().style.layout.display, rf_layout::Display::None, "content: none hides the marker");
    assert_eq!(after(&ui, items[2]), "***");
    // a new rule for the name: the markers follow
    ui.set_stylesheet("more", "@counter-style stars { system: cyclic; symbols: '+' }").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(marker(&ui, items[1]).as_deref(), Some("+. "));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

/// Quotes, pictures and counter styles in an incremental update give what
/// a full update gives.
#[test]
fn generated_content_is_the_same_as_after_a_full_update() {
    let css = "@counter-style tick { system: cyclic; symbols: '*' '+'; suffix: '' }
               .l { counter-reset: n; quotes: '<' '>' '(' ')' } .i { counter-increment: n }
               .i::before { content: open-quote counter(n, tick) } .i::after { content: close-quote }
               .p::before { content: 'a' linear-gradient(red, blue) / 'pic' }";
    let run = |full: bool| {
        let (mut ui, root) = page(css);
        let l = ui.add(Some(root), "box", "class: l").unwrap();
        let a = ui.add(Some(l), "box", "class: i").unwrap();
        let b = ui.add(Some(a), "box", "class: i").unwrap();
        let c = ui.add(Some(l), "box", "class: i p").unwrap();
        ui.update(400.0, 600.0);
        ui.set(a, "class", "p").unwrap();
        let d = ui.add(None, "box", "class: i").unwrap();
        ui.insert_child(l, 0, d).unwrap();
        if full {
            ui.frame.invalidate();
        }
        ui.update(400.0, 600.0);
        [d, a, b, c].map(|n| (before(&ui, n), after(&ui, n), before_pieces(&ui, n)))
    };
    let (inc, full) = (run(false), run(true));
    assert_eq!(inc, full);
    assert_eq!([inc[0].0.as_str(), inc[2].0.as_str()], ["<*", "<+"]);
}
