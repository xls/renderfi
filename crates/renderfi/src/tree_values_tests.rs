//! The newer value functions: `attr()` with a type in any property,
//! `sibling-index()`, `sibling-count()`, `if()`, `progress()` and
//! `contrast-color()`.

use crate::{NodeId, Ui};

fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

fn width(ui: &Ui, id: &str) -> f32 {
    ui.layout(ui.find(id).unwrap()).unwrap().rect.width
}

#[test]
fn attr_with_a_type_in_any_property() {
    let mut ui = page(
        ".bar { width: attr(data-w px, 5px); height: 10; flex-shrink: 0 } .pct { width: attr(data-p %); height: 10 } .op { opacity: attr(data-o number); height: 10 } .c { background-color: attr(data-c type(<color>), red); height: 10 }",
        r##"<box style="width: 200; flex-direction: column; align-items: flex-start">
             <box id="a" class="bar" data-w="40"/>
             <box id="b" class="bar" data-w="70"/>
             <box id="none" class="bar"/>
             <box id="bad" class="bar" data-w="wide"/>
             <box id="p" class="pct" data-p="25"/>
             <box id="o" class="op" data-o="0.5"/>
             <box id="c" class="c" data-c="#00ff00"/>
           </box>"##,
    );
    assert_eq!((width(&ui, "a"), width(&ui, "b")), (40.0, 70.0), "two alike nodes, two widths");
    assert_eq!((width(&ui, "none"), width(&ui, "bad")), (5.0, 5.0), "the fallback");
    assert_eq!(width(&ui, "p"), 50.0);
    assert_eq!(ui.layout(ui.find("o").unwrap()).unwrap().style.paint.opacity, 0.5);
    assert_eq!(ui.layout(ui.find("c").unwrap()).unwrap().style.paint.background, 0xff00_ff00);
    // a change of the attribute styles the node again (incremental)
    let a = ui.find("a").unwrap();
    ui.set(a, "data-w", "90").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, "a"), 90.0);
}

#[test]
fn sibling_index_and_count() {
    let mut ui = page(
        ".row { display: flex } .row > box { width: calc(sibling-index() * 10px); height: calc(sibling-count() * 1px); flex-shrink: 0 }",
        r#"<box id="row" class="row"><box id="a"/><box id="b"/><box id="c"/></box>"#,
    );
    assert_eq!((width(&ui, "a"), width(&ui, "b"), width(&ui, "c")), (10.0, 20.0, 30.0));
    assert_eq!(ui.layout(ui.find("a").unwrap()).unwrap().rect.height, 3.0);
    // a new first child moves the others on (incremental equals a fresh page)
    let row = ui.find("row").unwrap();
    let first = ui.add(None, "box", "").unwrap();
    ui.insert_child(row, 0, first).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, "a"), width(&ui, "c")), (20.0, 40.0));
    assert_eq!(ui.layout(ui.find("c").unwrap()).unwrap().rect.height, 4.0);
    let fresh = page(
        ".row { display: flex } .row > box { width: calc(sibling-index() * 10px); height: calc(sibling-count() * 1px); flex-shrink: 0 }",
        r#"<box class="row"><box/><box id="a"/><box id="b"/><box id="c"/></box>"#,
    );
    for id in ["a", "b", "c"] {
        assert_eq!(ui.layout(ui.find(id).unwrap()).unwrap().rect, fresh.layout(fresh.find(id).unwrap()).unwrap().rect, "{id}");
    }
}

#[test]
fn if_picks_the_first_branch_that_holds() {
    let mut ui = page(
        ".a { --size: big; width: if(style(--size: big): 80px; else: 20px); height: 10 }
         .b { width: if(style(--size: big): 80px; else: 20px); height: 10 }
         .c { --on: 1; width: if(not style(--on: 1): 5px; style(--on) and style(--size: big): 7px; style(--on): 30px); height: 10 }
         .d { width: if(media(width > 1px): 5px; else: if(style(--x): 1px; else: 60px)); height: 10 }",
        r#"<box style="flex-direction: column; align-items: flex-start"><box id="a" class="a"/><box id="b" class="b"/><box id="c" class="c"/><box id="d" class="d"/></box>"#,
    );
    assert_eq!((width(&ui, "a"), width(&ui, "b"), width(&ui, "c"), width(&ui, "d")), (80.0, 20.0, 30.0, 60.0));
    // a variable that changes picks another branch
    ui.set_stylesheet("t2", ".b { --size: big }").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, "b"), 80.0);
}

#[test]
fn progress_and_contrast_color() {
    let ui = page(
        ".p { opacity: progress(25px, 0px, 100px); width: calc(progress(150, 100, 200) * 100px); height: 10 }
         .over { opacity: progress(300px, 0px, 100px); height: 10 }
         .light { background-color: #f0f0f0; color: contrast-color(#f0f0f0); height: 10 }
         .dark { background-color: #102030; color: contrast-color(#102030); height: 10 }",
        r#"<box style="flex-direction: column; align-items: flex-start"><box id="p" class="p"/><box id="over" class="over"/><text id="light" class="light">a</text><text id="dark" class="dark">a</text></box>"#,
    );
    let style = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.clone();
    assert_eq!(style("p").paint.opacity, 0.25);
    assert_eq!(width(&ui, "p"), 50.0);
    assert_eq!(style("over").paint.opacity, 1.0, "clamped to 0..1");
    assert_eq!(style("light").text.color, 0xff00_0000);
    assert_eq!(style("dark").text.color, 0xffff_ffff);
}

#[test]
fn nodes_with_attr_do_not_share_a_style() {
    // many alike rows: the shared sheets must not give one row's width to another
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".r { width: attr(data-w px); height: 2; flex-shrink: 0 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let rows: Vec<NodeId> = (0..50)
        .map(|i| {
            let r = ui.add(Some(root), "box", "").unwrap();
            ui.set(r, "class", "r").unwrap();
            ui.set(r, "data-w", (i * 3).to_string().as_str()).unwrap();
            r
        })
        .collect();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(ui.layout(*r).unwrap().rect.width, (i * 3) as f32);
    }
}

/// attr(), sibling-index() and if() in a `style` attribute and in
/// `set_style`, as in a sheet (they were refused there: the value was read
/// at once, before the node's attributes and place were known).
#[test]
fn the_value_functions_work_in_a_style_attribute_and_set_style() {
    // (no stylesheet: the declarations make the cascade run by themselves)
    let mut ui = Ui::with_threads(1);
    let markup = r##"<box style="flex-direction: column; align-items: flex-start">
        <box id="a" data-w="30" style="width: attr(data-w px, 5px); height: 2"/>
        <box id="b" style="width: calc(sibling-index() * 10px); height: 2; --size: big; padding-top: if(style(--size: big): 6px; else: 1px)"/>
        <box id="c" data-c="#00ff00" style="height: 2"/>
      </box>"##;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    let c = ui.find("c").unwrap();
    ui.set_style(c, "width: calc(sibling-index() * 7px); background-color: attr(data-c type(<color>), red)").unwrap();
    ui.update(400.0, 300.0);
    let l = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().clone();
    assert_eq!(l("a").rect.width, 30.0);
    // (border-box: the 6px of padding of the if() make the box 6 high, the else branch 2)
    assert_eq!((l("b").rect.width, l("b").rect.height), (20.0, 6.0));
    assert_eq!(l("c").rect.width, 21.0);
    assert_eq!(l("c").style.paint.background, 0xff00_ff00);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}
