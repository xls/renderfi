//! Restyling a big UI: 51,026 nodes and 2,003 rules (classes, ids, types,
//! descendant and child combinators, pseudo-classes, attributes). Each
//! step makes one change and updates; it prints the style time, how many
//! nodes got a new style and how many had their selectors matched again.
//!
//!   cargo run --release -p renderfi --example selector_bench

use renderfi::{Input, NodeId, Ui};
use rf_util::Rng;

const PANELS: usize = 25;
const ROWS: usize = 40;
const CELLS: usize = 10;
const RULES: usize = 2000;
/// Classes the rules use, `c0` to `c399`.
const CLASSES: usize = 400;
const W: f32 = 1600.0;
const H: f32 = 1000.0;

fn class(r: &mut Rng) -> String {
    format!("c{}", r.below(CLASSES))
}

/// 2,000 rules of the kinds real sheets have.
fn stylesheet(r: &mut Rng) -> String {
    let mut css = String::new();
    for i in 0..RULES {
        let (a, b, c) = (class(r), class(r), class(r));
        let sel = match r.below(14) {
            0 | 1 => format!(".{a}"),
            2 => format!("#r{}", r.below(PANELS * ROWS)),
            3 => format!("{}.{a}", r.pick(&["text", "box"])),
            4 => format!(".{a} .{b}"),
            5 => format!(".panel .{a} text"),
            6 => format!(".{a} > .{b}"),
            7 => format!(".row > .cell .{a}"),
            8 => format!(".{a}:hover"),
            9 => format!("{} .{a}", r.pick(&[".row:hover", ".cell:hover >", ".badge:hover"])),
            10 => format!(".{a}{}", r.pick(&[":focus", ":first-child", ":last-child", ":focus-visible"])),
            11 => format!("[kind={}] .{a}", r.pick(&["a", "b", "c"])),
            12 => format!("{} .{a}", r.pick(&["tagged[kind=b]", "[kind] >", ".row:last-child"])),
            _ => format!(".{a} .{b} .{c}"),
        };
        let decl = match r.below(10) {
            0 => format!("padding: {}", 1 + i % 4),
            1..=4 => format!("color: #{:06x}", r.bits() & 0xffffff),
            _ => format!("background-color: #{:06x}", r.bits() & 0xffffff),
        };
        css.push_str(&format!("{sel} {{ {decl} }}\n"));
    }
    // a class the steps below toggle, used in ancestor positions
    css.push_str(".hot .label { color: #ff8000 } .hot > .cell { background-color: #302010 } .hot .badge text { padding: 1 }\n");
    css
}

/// A node with a role class and, mostly, one of the rule classes.
fn node(ui: &mut Ui, r: &mut Rng, parent: NodeId, ty: &str, role: &str) -> NodeId {
    let n = ui.add(Some(parent), ty, "").unwrap();
    let classes = if r.below(10) < 7 { format!("{role} {}", class(r)) } else { role.to_string() };
    ui.set(n, "class", classes).unwrap();
    n
}

/// A row: a `tagged` node with `kind`, ten cells, each a label, an icon
/// and a badge with a text: 51 nodes.
fn row(ui: &mut Ui, r: &mut Rng, panel: NodeId, at: usize, id: usize) -> NodeId {
    let row = ui.context_mut().create("tagged").unwrap();
    ui.set(row, "class", format!("row {}", class(r))).unwrap();
    ui.set(row, "id", format!("r{id}")).unwrap();
    ui.set(row, "kind", *r.pick(&["a", "b", "c", "d"])).unwrap();
    for _ in 0..CELLS {
        let cell = node(ui, r, row, "box", "cell");
        ui.set(cell, "focusable", true).unwrap();
        let label = node(ui, r, cell, "text", "label");
        ui.set(label, "text", "label").unwrap();
        node(ui, r, cell, "box", "icon");
        let badge = node(ui, r, cell, "box", "badge");
        let t = node(ui, r, badge, "text", "count");
        ui.set(t, "text", "3").unwrap();
    }
    ui.insert_child(panel, at, row).unwrap();
    row
}

struct Tree {
    root: NodeId,
    panels: Vec<NodeId>,
    rows: Vec<NodeId>,
}

fn build(ui: &mut Ui, r: &mut Rng) -> Tree {
    ui.context_mut().add_type("tagged", "box", "", &[], vec![renderfi::native::prop("kind", renderfi::Kind::String, "")]).unwrap();
    ui.set_stylesheet("main", &stylesheet(r)).unwrap();
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set(root, "class", "app").unwrap();
    ui.set_root(root).unwrap();
    let (mut panels, mut rows) = (Vec::new(), Vec::new());
    for p in 0..PANELS {
        let panel = node(ui, r, root, "box", "panel");
        ui.set(panel, "id", format!("p{p}")).unwrap();
        ui.set_style(panel, "flex-direction: column").unwrap();
        for i in 0..ROWS {
            rows.push(row(ui, r, panel, usize::MAX, p * ROWS + i));
        }
        panels.push(panel);
    }
    Tree { root, panels, rows }
}

/// Run `step` `n` times (each followed by an update) and print the averages.
fn measure(ui: &mut Ui, name: &str, n: usize, mut step: impl FnMut(&mut Ui, usize)) {
    let (mut style, mut total, mut styled, mut matched) = (0u128, 0u128, 0usize, 0usize);
    for i in 0..n {
        step(ui, i);
        let s = ui.update(W, H);
        style += s.style_micros;
        total += s.layout_micros;
        styled += s.styled;
        matched += s.matched;
    }
    let n128 = n as u128;
    println!("{name:<40} style {:>7} us   update {:>7} us   styled {:>6}   matched {:>6}", style / n128, total / n128, styled / n, matched / n);
}

fn main() {
    let mut ui = Ui::with_threads(1);
    let mut r = Rng::new(0x5EED_1234_ABCD_0001);
    let t = rf_util::time::Instant::now();
    let tree = build(&mut ui, &mut r);
    let built = t.elapsed();
    let t = rf_util::time::Instant::now();
    let first = ui.update(W, H);
    println!("{} nodes, {RULES} rules: built in {:.1} ms, first update {:.1} ms (style {:.1} ms)", first.nodes, built.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3, first.style_micros as f64 / 1e3);

    let n = 40;
    let a_row = tree.rows[ROWS + 7];
    let panel = tree.panels[3];
    let toggle = |node: NodeId, class: &'static str| move |ui: &mut Ui, _| drop(ui.toggle_class(node, class));
    measure(&mut ui, "class on a row (51 nodes)", n, toggle(a_row, "hot"));
    measure(&mut ui, "class on a panel (2,041 nodes)", n, toggle(panel, "hot"));
    measure(&mut ui, "class on the root (all nodes)", n, toggle(tree.root, "hot"));
    measure(&mut ui, "class no rule uses, on the root", n, toggle(tree.root, "unused"));
    measure(&mut ui, "attribute on a row", n, |ui, i| drop(ui.set(a_row, "kind", ["a", "b", "c", "d"][i % 4])));
    // the pointer over cells of the rows on screen
    let cells: Vec<NodeId> = tree.rows.iter().take(ROWS).flat_map(|&r| ui.context().node(r).unwrap().children.clone()).filter(|&c| ui.layout(c).is_some_and(|l| l.rect.y + l.rect.height < H)).collect();
    let centers: Vec<(f32, f32)> = cells.iter().map(|&c| ui.layout(c).unwrap().rect).map(|r| (r.x + r.width / 2.0, r.y + r.height / 2.0)).collect();
    measure(&mut ui, "hover (pointer over another cell)", n, |ui, i| {
        let (x, y) = centers[(i * 7) % centers.len()];
        drop(ui.input(Input::PointerMove { x, y }));
    });
    ui.input(Input::PointerLeave);
    ui.update(W, H);
    measure(&mut ui, "focus (another cell)", n, |ui, i| ui.focus(Some(cells[(i * 11) % cells.len()])));
    ui.focus(None);
    ui.update(W, H);
    let mut added = Vec::new();
    let mut r2 = Rng::new(77);
    measure(&mut ui, "insert a row (51 nodes) in a panel", n, |ui, i| added.push(row(ui, &mut r2, panel, 3, 100_000 + i)));
    measure(&mut ui, "remove a row from a panel", n, |ui, i| ui.destroy(added[i]).unwrap());
}
