//! `<show>` and `<repeat>` exist for the markup's logic only: selectors do
//! not see them. Their children count as children of the node above, as a
//! condition or a list of React adds no element.

use crate::*;

const PAGE: &str = r#"<link rel="preset" href="html">
<body style="margin: 0; display: flex; gap: 10px">
  <style>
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
