//! An empty text (a bound value that is "", an empty `<text>`) in a flex
//! or grid box of a web page is no item: no gap beside it, no cell, no
//! baseline (gap 321). As the value comes and goes an update equals a new
//! build.

use crate::*;

const PAGE: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 14px sans-serif">
<span id="a" style="display: inline-flex; gap: 20px">{won}<span style="width: 40px; height: 20px"></span></span>
<div id="g" style="display: grid; grid-template-columns: 50px 50px; gap: 10px; width: 110px"><text>{won}</text><i id="i">x</i></div>
<div id="f" style="display: flex; gap: 7px">{won}<b id="b">y</b>{won}</div>
</body>"#;

fn build(won: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("won", won);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn an_empty_text_is_no_flex_or_grid_item() {
    let ui = build("");
    assert_eq!(rect(&ui, "a").2, 40.0, "no gap for the empty text\n{}", ui.dump_tree());
    assert_eq!(rect(&ui, "i").0, rect(&ui, "g").0, "the i is in the first cell");
    assert_eq!(rect(&ui, "b").0, rect(&ui, "f").0, "the b is the first item");
    let won = build("Won ");
    assert!(rect(&won, "a").2 > 60.0);
    assert!(rect(&won, "i").0 >= rect(&won, "g").0 + 60.0, "the i is in the second cell");
    let mut inc = build("");
    for (k, v) in ["Won ", "", " ", "Won ", ""].into_iter().enumerate() {
        inc.set_data("won", v);
        inc.update(300.0, 300.0);
        assert_eq!(inc.dump_tree(), build(v).dump_tree(), "step {k}: {v:?}");
    }
}
