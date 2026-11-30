//! A small corpus of modern CSS, one case per feature, with the layout
//! boxes and computed values it must give (txt goldens in
//! `tests/golden/parity`). The snippets are written for this test (no
//! third-party files). Each case also says a few values by hand, so a
//! golden can not quietly hold a wrong answer.
//!
//! A case is a stylesheet and markup; the dump lists every node with an
//! `id`: its border box, and its color, font weight, text lines and
//! corner radii. `RF_BLESS=1` writes the goldens (see `rf_testkit::Golden`).

use renderfi::{NodeId, Ui};
use rf_testkit::Golden;
use std::fmt::Write as _;
use std::path::PathBuf;

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden/parity"), here.join("../../out/golden/parity"))
}

/// Lay out `markup` with `css` in a 400 x 300 window. No warnings allowed.
fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", css).unwrap_or_else(|e| panic!("{e:?}"));
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

/// The nodes with an id, in tree order, as text.
fn dump(ui: &Ui) -> String {
    let mut out = String::new();
    let mut stack: Vec<NodeId> = ui.context().root().into_iter().collect();
    while let Some(n) = stack.pop() {
        if let Some(id) = ui.get(n, "id").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty())
            && let Some(l) = ui.layout(n)
        {
            let r = l.rect;
            let t = &l.style.text;
            let lines = l.text.as_ref().map_or(0, |t| t.lines.len());
            let radii = l.style.paint.radii_in(r.width, r.height);
            let _ = writeln!(out, "{id}: {} {} {} {} color #{:08x} weight {} lines {lines} radius {:?}", r.x, r.y, r.width, r.height, t.color, t.weight, radii[0]);
        }
        let kids = &ui.context().node(n).unwrap().children;
        stack.extend(kids.iter().rev());
    }
    out
}

fn case(name: &str, css: &str, markup: &str, check: impl FnOnce(&Ui)) {
    let ui = page(css, markup);
    check(&ui);
    golden().check(name).text("txt", &dump(&ui)).finish();
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no {id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn color(ui: &Ui, id: &str) -> u32 {
    ui.layout(ui.find(id).unwrap()).unwrap().style.text.color
}

#[test]
fn nesting() {
    case(
        "nesting",
        ".card { width: 200px; color: #111111; &:first-child { color: #222222 } .title { color: #333333 } > .foot { height: 10px } @media (min-width: 300px) { width: 250px } }",
        r#"<box style="flex-direction: column"><box id="a" class="card"><text id="t" class="title">x</text><box id="f" class="foot"/></box><box id="b" class="card"/></box>"#,
        |ui| {
            assert_eq!(rect(ui, "a").2, 250.0);
            assert_eq!(color(ui, "a"), 0xFF22_2222);
            assert_eq!(color(ui, "b"), 0xFF11_1111);
            assert_eq!(color(ui, "t"), 0xFF33_3333);
            assert_eq!(rect(ui, "f").3, 10.0);
        },
    );
}

#[test]
fn media_queries() {
    case(
        "media",
        "#a { width: 10px } @media (orientation: landscape) and (400px <= width < 500px) { #a { width: 20px } } @media not all and (prefers-color-scheme: dark), print { #b { width: 30px } } @media (hover: hover) or (pointer: coarse) { #c { width: 40px } }",
        r#"<box><box id="a"/><box id="b"/><box id="c"/></box>"#,
        |ui| {
            assert_eq!((rect(ui, "a").2, rect(ui, "b").2, rect(ui, "c").2), (20.0, 30.0, 40.0));
        },
    );
}

#[test]
fn paint_boxes() {
    case(
        "paint",
        "#a { width: 100px; height: 50px; border-radius: 50%; background: conic-gradient(red, blue) } #b { width: 80px; height: 80px; border: 6px double red; background: #00ff00 padding-box; border-top-left-radius: 10% 20px }",
        r#"<box><box id="a"/><box id="b"/></box>"#,
        |ui| {
            let l = ui.layout(ui.find("a").unwrap()).unwrap();
            assert_eq!(l.style.paint.radii_in(100.0, 50.0)[0], [50.0, 25.0]);
        },
    );
}

#[test]
fn grid_areas_and_auto_fill() {
    case(
        "grid",
        ".g { display: grid; width: 330px; gap: 10px; grid-template: \"head head\" 20px \"side main\" 30px / 100px 1fr } .h { grid-area: head } .s { grid-area: side } .m { grid-area: main } \
         .f { display: grid; width: 330px; column-gap: 10px; grid-template-columns: repeat(auto-fill, 100px); grid-auto-rows: 10px }",
        r#"<box style="flex-direction: column"><box id="g" class="g"><box id="m" class="m"/><box id="h" class="h"/><box id="s" class="s"/></box><box class="f"><box id="f1"/><box id="f2"/><box id="f3"/><box id="f4"/></box></box>"#,
        |ui| {
            assert_eq!(rect(ui, "h"), (0.0, 0.0, 330.0, 20.0));
            assert_eq!(rect(ui, "s"), (0.0, 30.0, 100.0, 30.0));
            assert_eq!(rect(ui, "m"), (110.0, 30.0, 220.0, 30.0));
            assert_eq!(rect(ui, "f4").0, 0.0);
            assert_eq!(rect(ui, "f3").0, 220.0);
        },
    );
}

#[test]
fn text_features() {
    case(
        "text",
        "text { width: 160px; font-size: 16px } #j { text-align: justify } #c { line-clamp: 2 } #w { word-spacing: 8px; width: auto } #v { font-weight: 450 }",
        r#"<box style="flex-direction: column; align-items: flex-start"><text id="j">one two three four five six seven eight nine</text><text id="c">one two three four five six seven eight nine ten eleven twelve</text><text id="w">a b c</text><text id="v">v</text></box>"#,
        |ui| {
            let lines = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().text.as_ref().unwrap().lines.len();
            assert_eq!(lines("c"), 2);
            assert_eq!(ui.layout(ui.find("v").unwrap()).unwrap().style.text.weight, 450);
        },
    );
}

#[test]
fn selectors() {
    case(
        "selectors",
        ":lang(fr) { color: #0000ff } :dir(rtl) { width: 33px } a:any-link { color: #ff0000 } mylib\\:x { width: 44px } .w-1\\/2 { width: 55px }",
        r#"<box lang="fr"><box id="a" dir="rtl"/><box id="b" class="w-1/2"/></box>"#,
        |ui| {
            assert_eq!(rect(ui, "a").2, 33.0);
            assert_eq!(color(ui, "a"), 0xFF00_00FF);
            assert_eq!(rect(ui, "b").2, 55.0);
        },
    );
}

#[test]
fn logical_and_container_units() {
    case(
        "units",
        ".c { container-type: inline-size; width: 200px } .c > box { width: 50cqw; height: 10px } #r { direction: rtl; width: 300px; height: 20px } #r > box { position: absolute; inset-inline-start: 10px; width: 5px; height: 5px }",
        r#"<box style="flex-direction: column"><box class="c"><box id="q"/></box><box id="r"><box id="s"/></box></box>"#,
        |ui| {
            assert_eq!(rect(ui, "q").2, 100.0);
            assert_eq!(rect(ui, "s").0, 285.0, "inline-start is the right side in rtl");
        },
    );
}

/// Generated content: quotes nest, `url()` makes a picture, `@counter-style`
/// writes the markers. Checked by hand (no golden).
#[test]
fn generated_content_quotes_pictures_and_counter_styles() {
    let mut ui = Ui::with_threads(1);
    ui.set_image("dot", 4, 4, vec![0xFF00_00FF; 16]);
    let css = "@counter-style paren { system: extends decimal; prefix: '('; suffix: ') ' }
         .q { quotes: '<' '>' '[' ']' } .q::before { content: open-quote } .q::after { content: close-quote }
         .list { display: block; list-style-type: paren } .li { display: list-item }
         .icon::before { content: url(dot) / 'Dot' }";
    ui.set_stylesheet("case", css).unwrap();
    let markup = r#"<box style="flex-direction: column"><text id="a" class="q">x</text><box class="q"><text id="b" class="q">y</text></box><box class="list"><text id="m" class="li">one</text><text class="li">two</text></box><box id="i" class="icon"/></box>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert!(ui.take_warnings().is_empty());
    let text = |ui: &Ui, n: NodeId| ui.get(n, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let kids = |ui: &Ui, n: NodeId| ui.context().node(n).unwrap().children.clone();
    let a = ui.find("a").unwrap();
    assert_eq!([text(&ui, kids(&ui, a)[0]), text(&ui, *kids(&ui, a).last().unwrap())], ["<", ">"]);
    let b = ui.find("b").unwrap();
    assert_eq!(text(&ui, kids(&ui, b)[0]), "[", "a quote in a quote takes the second pair");
    let m = ui.find("m").unwrap();
    assert_eq!(text(&ui, kids(&ui, m)[0]), "(1) ");
    let i = ui.find("i").unwrap();
    let picture = kids(&ui, kids(&ui, i)[0])[0];
    assert_eq!(ui.layout(picture).unwrap().rect.width, 4.0);
    assert!(ui.dump_accessibility().contains("\"Dot\""));
}
