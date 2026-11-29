//! CSS Grid subgrids as the web writes them: `grid-template-columns:
//! subgrid`, `grid-template-rows: subgrid`, line names and gaps.

use crate::*;

/// Lay out `markup` with `css` in a 400 x 300 window. No warnings allowed.
fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

/// The border box of the node with this id, in the window.
fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no {id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn subgrid_columns_take_the_parent_tracks() {
    // 100px 1fr 50px in 400 with gaps of 10: 1fr = 230
    let ui = page(
        ".g { display: grid; grid-template-columns: 100px 1fr 50px; column-gap: 10px; width: 400px }
         .s { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid }
         .s > box { height: 10px }",
        r#"<box style="align-items: flex-start"><box class="g"><box id="s" class="s"><box id="a"/><box id="b"/><box id="c"/></box></box></box>"#,
    );
    assert_eq!(rect(&ui, "s"), (0.0, 0.0, 400.0, 10.0));
    assert_eq!(rect(&ui, "a"), (0.0, 0.0, 100.0, 10.0));
    assert_eq!(rect(&ui, "b"), (110.0, 0.0, 230.0, 10.0));
    assert_eq!(rect(&ui, "c"), (350.0, 0.0, 50.0, 10.0));
}

#[test]
fn subgrid_rows_line_up_the_parts_of_cards() {
    // each card spans both rows; the titles share row 1, the bodies row 2
    let ui = page(
        ".cards { display: grid; grid-template-columns: 100px 100px; row-gap: 4px }
         .card { display: grid; grid-row: span 2; grid-template-rows: subgrid; padding: 6px }",
        r#"<box style="align-items: flex-start"><box id="cards" class="cards">
             <box id="c1" class="card"><box id="t1" style="height: 20px"/><box id="b1" style="height: 50px"/></box>
             <box id="c2" class="card"><box id="t2" style="height: 40px"/><box id="b2" style="height: 30px"/></box>
           </box></box>"#,
    );
    // row 1: 40 + the top padding 6; row 2: 50 + the bottom padding 6
    assert_eq!(rect(&ui, "cards").3, 46.0 + 4.0 + 56.0);
    // (a box with a height of its own keeps it, at the start of its row)
    assert_eq!(rect(&ui, "t1"), (6.0, 6.0, 88.0, 20.0));
    assert_eq!(rect(&ui, "b1"), (6.0, 50.0, 88.0, 50.0));
    assert_eq!(rect(&ui, "b2"), (106.0, 50.0, 88.0, 30.0));
}

#[test]
fn subgrid_line_names_and_its_own_gap() {
    let ui = page(
        ".g { display: grid; grid-template-columns: [full-start] 50px [main-start] 100px [main-end] 50px [full-end]; column-gap: 10px; width: 220px }
         .s { display: grid; grid-column: full; grid-template-columns: subgrid [a] [b]; column-gap: 20px }
         .s > box { height: 10px }",
        r#"<box style="align-items: flex-start"><box class="g"><box class="s">
             <box id="main" style="grid-column: main"/><box id="b" style="grid-column: b / -1"/><box id="first" style="grid-column: a"/>
           </box></box></box>"#,
    );
    // the gaps of 10 become 20 around their middles: the main track is 60 + 5 .. 170 - 5
    assert_eq!(rect(&ui, "main"), (65.0, 0.0, 100.0 - 10.0, 10.0));
    assert_eq!(rect(&ui, "b"), (65.0, 10.0, 220.0 - 65.0, 10.0));
    assert_eq!(rect(&ui, "first"), (0.0, 20.0, 45.0, 10.0));
}

#[test]
fn subgrid_items_size_auto_tracks() {
    let ui = page(
        ".g { display: inline-grid; grid-template-columns: auto auto }
         .s { display: grid; grid-column: span 2; grid-template-columns: subgrid; padding-left: 7px }",
        r#"<box style="align-items: flex-start"><box id="g" class="g">
             <box style="width: 30px; height: 5px"/><box style="width: 10px; height: 5px"/>
             <box class="s"><box id="wide" style="width: 80px; height: 5px"/><box style="width: 20px; height: 5px"/></box>
           </box></box>"#,
    );
    // column 1: 80 + the padding 7; column 2: 20
    assert_eq!(rect(&ui, "g").2, 107.0);
    assert_eq!(rect(&ui, "wide"), (7.0, 5.0, 80.0, 5.0));
}

#[test]
fn subgrid_outside_a_grid_is_none() {
    let ui = page(
        ".s { display: grid; grid-template-columns: subgrid; width: 100px }",
        r#"<box style="align-items: flex-start"><box class="s"><box id="a" style="height: 5px"/><box id="b" style="height: 5px"/></box></box>"#,
    );
    assert_eq!(rect(&ui, "a"), (0.0, 0.0, 100.0, 5.0));
    assert_eq!(rect(&ui, "b"), (0.0, 5.0, 100.0, 5.0));
}
