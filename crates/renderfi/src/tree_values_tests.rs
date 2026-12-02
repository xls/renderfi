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
    assert_eq!((width(&ui, "a"), width(&ui, "b"), width(&ui, "c"), width(&ui, "d")), (80.0, 20.0, 30.0, 5.0));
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

/// Alike nodes with the same value for the attribute that `attr()` reads
/// take one sheet (the icons of a page, all with `width="24"`). A node
/// whose attribute changes gets its own value; the others keep theirs.
#[test]
fn nodes_with_the_same_attr_share_a_sheet() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".r { width: attr(data-w px, 7px); height: 2; flex-shrink: 0 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let rows: Vec<NodeId> = (0..60)
        .map(|i| {
            let r = ui.add(Some(root), "box", "").unwrap();
            ui.set(r, "class", "r").unwrap();
            // (every fourth row has no attribute: the fallback)
            if i % 4 != 3 {
                ui.set(r, "data-w", ((i % 4 + 1) * 10).to_string().as_str()).unwrap();
            }
            r
        })
        .collect();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let want = |i: usize| if i % 4 == 3 { 7.0 } else { ((i % 4 + 1) * 10) as f32 };
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(ui.layout(*r).unwrap().rect.width, want(i), "row {i}");
    }
    // (the root, and one sheet for each of the four kinds of row)
    assert!(ui.frame.totals.sheets <= 6, "{} sheets made for 60 rows of four kinds", ui.frame.totals.sheets);
    // one row gets another value, one loses its attribute, one gets one
    ui.set(rows[4], "data-w", "90").unwrap();
    ui.set(rows[5], "data-w", false).unwrap();
    ui.set(rows[7], "data-w", "30").unwrap();
    ui.update(400.0, 300.0);
    for (i, r) in rows.iter().enumerate() {
        let w = match i {
            4 => 90.0,
            5 => 7.0,
            7 => 30.0,
            _ => want(i),
        };
        assert_eq!(ui.layout(*r).unwrap().rect.width, w, "row {i} after the changes");
    }
    // and back
    ui.set(rows[4], "data-w", "10").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(rows[4]).unwrap().rect.width, 10.0);
    assert_eq!(ui.layout(rows[0]).unwrap().rect.width, 10.0);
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

/// The value functions inside shorthands: the shorthand waits until they
/// are known and is split then, as with `var()`.
#[test]
fn the_value_functions_work_inside_shorthands() {
    use rf_layout::Dimension::Px;
    let css = "
        box { height: 4; flex-shrink: 0 }
        #m { margin: attr(data-n px) 0 }
        #p { padding: calc(sibling-index() * 2px) }
        #b1 { border: attr(data-n px) solid red }
        #b2 { border: 2px solid attr(data-c type(<color>)) }
        #b3 { border: 2px solid contrast-color(#102030) }
        #b4 { border: calc(progress(50px, 0px, 100px) * 4px) solid red }
        #b5 { --x: 1; border: if(style(--x: 1): 3px; else: 1px) solid red }
        #bg1 { background: attr(data-c type(<color>)) }
        #bg2 { background: contrast-color(#f0f0f0) }
        #f { flex: attr(data-n number) }
        #i { position: absolute; inset: attr(data-n px) }
        #g { display: flex; gap: attr(data-n px) }
        #r { border-radius: attr(data-n px) }
        #o { outline: attr(data-n px) solid attr(data-c type(<color>)) }
        #t { transition: opacity attr(data-n s) }
        #t.fade { opacity: 0.2 }
        #fo { font: calc(attr(data-n number) * 5px) serif }
        #mq { width: if(media(width > 100px): 50px; else: 10px) }
        #mq2 { width: if(media(width > 1000px): 50px; else: 10px) }
        #sq { width: if(supports(display: grid): 30px; else: 5px) }
        #sq2 { width: if(supports(display: bogus): 30px; else: 5px) }
        #mb { margin: if(media(width > 100px): 7px; else: 1px) 0 }
    ";
    let ids = ["m", "p", "b1", "b2", "b3", "b4", "b5", "bg1", "bg2", "f", "i", "g", "r", "o", "t", "fo", "mq", "mq2", "sq", "sq2", "mb"];
    let boxes: String = ids.iter().map(|id| format!(r##"<box id="{id}" data-n="4" data-c="#00ff00"/>"##)).collect();
    let mut ui = page(css, &format!(r#"<box style="flex-direction: column; align-items: flex-start">{boxes}</box>"#));
    // a transition of 4 s (from attr()) starts at the old value
    let t = ui.find("t").unwrap();
    ui.set(t, "class", "fade").unwrap();
    ui.update(400.0, 300.0);
    let fading = ui.layout(t).unwrap().style.paint.opacity > 0.9;
    let s = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.clone();
    let mut bad = Vec::new();
    let mut check = |what: &str, ok: bool| {
        if !ok {
            bad.push(what.to_string());
        }
    };
    check("margin", s("m").layout.margin.top == Px(4.0) && s("m").layout.margin.left == Px(0.0));
    check("padding", s("p").layout.padding.left == Px(4.0));
    check("border attr width", s("b1").layout.border.top == 4.0 && s("b1").paint.border_color == 0xffff_0000);
    check("border attr color", s("b2").paint.border_color == 0xff00_ff00 && s("b2").layout.border.top == 2.0);
    check("border contrast-color", s("b3").paint.border_color == 0xffff_ffff);
    check("border progress", s("b4").layout.border.top == 2.0);
    check("border if", s("b5").layout.border.top == 3.0);
    check("background attr", s("bg1").paint.background == 0xff00_ff00);
    check("background contrast-color", s("bg2").paint.background == 0xff00_0000);
    check("flex", s("f").layout.flex_grow == 4.0);
    check("inset", s("i").layout.inset.top == Px(4.0) && s("i").layout.inset.left == Px(4.0));
    check("gap", s("g").layout.gap.width == 4.0);
    check("border-radius", s("r").paint.border_radius == 4.0);
    check("outline", s("o").paint.deco.as_ref().is_some_and(|d| d.outline.width == 4.0 && d.outline.color == 0xff00_ff00));
    check("transition", fading);
    check("font", s("fo").text.font_size == 20.0);
    check("if media", width(&ui, "mq") == 50.0 && width(&ui, "mq2") == 10.0);
    check("if supports", width(&ui, "sq") == 30.0 && width(&ui, "sq2") == 5.0);
    check("if media in margin", s("mb").layout.margin.top == Px(7.0));
    assert!(bad.is_empty(), "{bad:?}");
    // a narrow window: the media() of the if()s is asked again
    ui.update(90.0, 300.0);
    assert_eq!(width(&ui, "mq"), 10.0);
    assert_eq!(ui.layout(ui.find("mb").unwrap()).unwrap().style.layout.margin.top, Px(1.0));
    // a new attribute splits the shorthand again: the same as a fresh page
    ui.update(400.0, 300.0);
    for id in ["b1", "bg1"] {
        let n = ui.find(id).unwrap();
        ui.set(n, "data-n", "6").unwrap();
        ui.set(n, "data-c", "#0000ff").unwrap();
    }
    ui.update(400.0, 300.0);
    let fresh_boxes: String = ids.iter().map(|id| if matches!(*id, "b1" | "bg1") { format!(r##"<box id="{id}" data-n="6" data-c="#0000ff"/>"##) } else { format!(r##"<box id="{id}" data-n="4" data-c="#00ff00"/>"##) }).collect();
    let fresh = page(css, &format!(r#"<box style="flex-direction: column; align-items: flex-start">{fresh_boxes}</box>"#));
    for id in ids.iter().filter(|id| **id != "t") {
        let (a, b) = (ui.layout(ui.find(id).unwrap()).unwrap(), fresh.layout(fresh.find(id).unwrap()).unwrap());
        assert_eq!((a.rect, &a.style.layout, a.style.paint.border_color, a.style.paint.background), (b.rect, &b.style.layout, b.style.paint.border_color, b.style.paint.background), "{id}");
    }
    assert_eq!(ui.layout(ui.find("b1").unwrap()).unwrap().style.layout.border.top, 6.0);
    assert_eq!(ui.layout(ui.find("bg1").unwrap()).unwrap().style.paint.background, 0xff00_00ff);
}
