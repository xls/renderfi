//! A node with `display: none` (the `hidden` attribute, also on an input
//! that rf-widgets makes a widget) is not in a line on a page of the HTML
//! preset: it makes no line, no strut, and takes no room in a line of
//! words (gap 200).

use crate::*;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 16px sans-serif">
<div id="a" style="width: 200px"><input type="file" hidden><div style="height: 40px"></div></div>
<div id="b" style="width: 200px"><span id="s" hidden>gone</span><div style="height: 40px"></div></div>
<div id="c" style="width: 200px"><span id="c1">ab</span> <input id="i" type="text" hidden> <b id="h" style="display: none">x</b> <span id="c2">cd</span></div>
<div id="d" style="width: 200px"><span id="d1">ab</span> <span id="d2">cd</span></div>
</body>"#;

fn build() -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

/// A hidden marker, a hidden `::before` and a hidden box alone in a text
/// lay out (a text of only hidden boxes is an empty text).
#[test]
fn hidden_generated_boxes_lay_out() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(r#"<link rel="preset" href="html"><body style="margin: 0"><style>.g::marker { content: none } .h::before { content: 'x'; display: none }</style><ul><li id="a" class="g">x</li><li class="h">y</li></ul><p id="p"><img hidden src="none.png"></p></body>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    assert!(rect(&ui, "a").3 > 10.0);
    assert_eq!(rect(&ui, "p").3, 0.0);
}

/// Hidden nodes alone before a block make no line; among words they take
/// no room. Shown by the page's style, they come back, and an update is
/// a new build each time.
#[test]
fn a_hidden_node_is_not_in_a_line() {
    let mut ui = build();
    assert_eq!(rect(&ui, "a").3, 40.0);
    assert_eq!(rect(&ui, "b").3, 40.0);
    let (c, d) = (rect(&ui, "c"), rect(&ui, "d"));
    assert_eq!(c.3, d.3);
    assert_eq!(rect(&ui, "c2").0, rect(&ui, "d2").0, "one space between the words");
    let steps: &[(&str, &str)] = &[("s", "display: inline"), ("h", "display: inline"), ("s", ""), ("h", "display: none")];
    for (k, &(id, style)) in steps.iter().enumerate() {
        let n = ui.find(id).unwrap();
        ui.set_style(n, style).unwrap();
        ui.update(300.0, 300.0);
        let mut fresh = Ui::with_threads(1);
        let root = fresh.load_markup(PAGE).unwrap();
        fresh.set_root(root).unwrap();
        for &(id2, style2) in &steps[..=k] {
            let n = fresh.find(id2).unwrap();
            fresh.set_style(n, style2).unwrap();
        }
        fresh.update(300.0, 300.0);
        assert_eq!(ui.dump_tree(), fresh.dump_tree(), "step {k}");
    }
    // ("s" shown: its line is back above the block)
    let n = ui.find("s").unwrap();
    ui.set_style(n, "display: inline").unwrap();
    ui.update(300.0, 300.0);
    assert!(rect(&ui, "b").3 > 40.0);
}
