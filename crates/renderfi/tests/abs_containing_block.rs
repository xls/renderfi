//! Gap 180: on a web page (the HTML preset) an absolute box is placed
//! against its containing block, the nearest positioned ancestor, not
//! against its parent when that is an HTML element without a `position`.
//! An axis without insets keeps the static position (where the parent's
//! flow puts it). In renderfi markup every box is a containing block, as
//! before. Chromium's numbers for the first cases are in the web probe
//! `abs-in-flex.rfml`.

use renderfi::Ui;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px/20px sans-serif">
  <style>.pos { position: relative } .h200 { height: 200px } .h260 { height: 260px }</style>
  <div id="cb" class={h} style="position: relative; width: 300px; border: 2px solid black">
    <div style="height: 100px"></div>
    <div id="row" class={row} style="display: flex; padding: 0 20px; height: 40px">
      <span>Name</span>
      <span id="top" style="position: absolute; top: 0; right: 12px; width: 50px; height: 30px"></span>
      <span id="side" style="position: absolute; left: 5px; width: 50px; height: 30px"></span>
      <span id="fill" style="position: absolute; left: 10px; right: 10px; bottom: 0; height: 10px"></span>
    </div>
    <div style="display: contents"><show when={on}><div><span id="deep" style="position: absolute; bottom: 4px; left: 0; width: 20px; height: 20px"></span></div></show></div>
  </div>
</body>"#;

fn page(row: &str, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("row", row);
    ui.set_data("h", format!("h{h}"));
    ui.set_data("on", true);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn an_absolute_box_is_placed_against_the_nearest_positioned_ancestor() {
    let ui = page("", 200.0);
    // the padding box of #cb: 2 2 300x200
    assert_eq!(rect(&ui, "top"), (2.0 + 300.0 - 12.0 - 50.0, 2.0, 50.0, 30.0));
    // no `top` or `bottom`: the static place in the flex row (its padding)
    assert_eq!(rect(&ui, "side"), (7.0, 102.0, 50.0, 30.0));
    // both insets: as wide as the block less them
    assert_eq!(rect(&ui, "fill"), (12.0, 192.0, 280.0, 10.0));
    // through a box with `display: contents` and a `<show>`
    assert_eq!(rect(&ui, "deep"), (2.0, 178.0, 20.0, 20.0));
}

#[test]
fn a_change_of_the_block_or_of_the_parent_places_the_box_again() {
    let mut ui = page("", 200.0);
    // the block grows: a box at its bottom follows
    ui.set_data("h", "h260");
    ui.update(400.0, 600.0);
    assert_eq!(rect(&ui, "fill"), (12.0, 252.0, 280.0, 10.0));
    assert_eq!(rect(&ui, "deep").1, 238.0);
    // the parent becomes positioned: it is the containing block now
    ui.set_data("row", "pos");
    ui.update(400.0, 600.0);
    assert_eq!(rect(&ui, "top"), (2.0 + 300.0 - 12.0 - 50.0, 102.0, 50.0, 30.0));
    assert_eq!(rect(&ui, "fill"), (12.0, 132.0, 280.0, 10.0));
    // and no longer
    ui.set_data("row", "");
    ui.update(400.0, 600.0);
    assert_eq!(rect(&ui, "top").1, 2.0);
    assert_eq!(rect(&ui, "fill"), (12.0, 252.0, 280.0, 10.0));
    // the same as a page built with these values
    let fresh = page("", 260.0);
    for id in ["top", "side", "fill", "deep"] {
        assert_eq!(rect(&ui, id), rect(&fresh, id), "{id}");
    }
}

#[test]
fn in_renderfi_markup_the_parent_is_the_containing_block() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="width: 300; height: 200; flex-direction: column">
  <box style="height: 100"/>
  <box style="height: 40"><box id="a" style="position: absolute; top: 0; right: 12; width: 50; height: 30"/></box>
</box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    assert_eq!(rect(&ui, "a"), (238.0, 100.0, 50.0, 30.0));
}
