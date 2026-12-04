//! `Ui::computed` and `Ui::computed_text` for a shorthand and its
//! longhands, whatever form the rules used: only the shorthand, only the
//! longhands, or both across rules. Each page is tried twice: as it is,
//! and with a rule that matches nothing but declares a longhand of every
//! family (the sheets then split `padding`, `margin`, `gap` and the others
//! into their longhands). The texts are what Chromium 155 gives for
//! getComputedStyle on the same page (a `<div class="a b">` with the text
//! color `rgb(255, 0, 0)`), but where a comment says that renderfi differs.

use renderfi::{Ui, Value};

/// A rule that matches nothing and declares a longhand of every family.
const SPLIT: &str = ".q { padding-top: 1px; margin-top: 1px; row-gap: 1px; overflow-x: hidden; border-top-width: 1px; border-top-style: solid; border-top-color: red; border-top-left-radius: 1px; scroll-padding-top: 1px; scroll-margin-top: 1px; overscroll-behavior-x: none; grid-row-start: 1; grid-column-start: 1; transition-duration: 1s; animation-duration: 1s }";

fn page(css: &str, split: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    let extra = if split { SPLIT } else { "" };
    let src = format!(r#"<link rel="preset" href="html"><style>{extra} {css}</style><body style="margin: 0; color: rgb(255, 0, 0)"><div id="a" class="a b">x</div></body>"#);
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

thread_local! {
    static WRONG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Each (property, Chromium's text) of `want` at `#a` on the page with
/// `css`. What differs is reported by [`done`].
fn check(css: &str, want: &[(&str, &str)]) {
    for split in [false, true] {
        let ui = page(css, split);
        let a = ui.find("a").unwrap();
        for (prop, text) in want {
            let got = ui.computed_text(a, prop);
            if got.as_deref() != Some(*text) {
                WRONG.with(|w| w.borrow_mut().push(format!("{prop} of `{css}` (split: {split}): {got:?}, Chromium {text:?}")));
            }
        }
    }
}

/// Fail with every difference that [`check`] found.
fn done() {
    let wrong = WRONG.with(|w| std::mem::take(&mut *w.borrow_mut()));
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn padding_margin_and_inset() {
    let pad = [("padding-top", "2px"), ("padding-right", "10px"), ("padding-bottom", "2px"), ("padding-left", "10px")];
    check(".a { padding: 2px 10px }", &[&[("padding", "2px 10px")][..], &pad].concat());
    check(".a { padding-top: 2px; padding-right: 10px; padding-bottom: 2px; padding-left: 10px }", &[&[("padding", "2px 10px")][..], &pad].concat());
    check(".a { padding: 2px 10px } .b { padding-top: 7px } .q { padding-left: 1px }", &[("padding", "7px 10px 2px"), ("padding-top", "7px"), ("padding-right", "10px"), ("padding-bottom", "2px"), ("padding-left", "10px")]);
    check(".a { padding: 1px 2px 3px 4px }", &[("padding", "1px 2px 3px 4px"), ("padding-left", "4px")]);
    check(".a { padding: 5px }", &[("padding", "5px"), ("padding-right", "5px")]);
    check("", &[("padding", "0px"), ("padding-top", "0px")]);
    check(".a { margin: 1px 2px 3px 4px }", &[("margin", "1px 2px 3px 4px"), ("margin-top", "1px"), ("margin-left", "4px")]);
    check(".a { margin-top: 1px; margin-right: 2px; margin-bottom: 3px; margin-left: 4px }", &[("margin", "1px 2px 3px 4px"), ("margin-bottom", "3px")]);
    check(".a { margin: 1px 2px } .b { margin-bottom: 5px }", &[("margin", "1px 2px 5px"), ("margin-top", "1px"), ("margin-right", "2px"), ("margin-bottom", "5px"), ("margin-left", "2px")]);
    check(".a { position: relative; inset: 1px 2px }", &[("inset", "1px 2px"), ("top", "1px"), ("right", "2px"), ("bottom", "1px"), ("left", "2px")]);
    check(".a { position: relative; top: 1px; right: 2px; bottom: 1px; left: 2px }", &[("inset", "1px 2px")]);
    check("", &[("inset", "auto"), ("top", "auto")]);
    done();
}

#[test]
fn padding_keeps_its_kind() {
    // `padding` is a property of four lengths: the value stays one (a
    // test with `computed("padding", "2 10")` compares it so)
    for css in [".a { padding: 2px 10px }", ".a { padding-top: 2px; padding-right: 10px; padding-bottom: 2px; padding-left: 10px }"] {
        for split in [false, true] {
            let ui = page(css, split);
            let a = ui.find("a").unwrap();
            assert_eq!(ui.computed(a, "padding"), Some(Value::Edges([2.0, 10.0, 2.0, 10.0])), "{css} (split: {split})");
        }
    }
    // a gap with two values is no number: the text
    let ui = page(".a { display: flex; gap: 3px 5px }", true);
    let a = ui.find("a").unwrap();
    assert_eq!(ui.computed(a, "gap"), Some(Value::from("3px 5px")));
    assert_eq!(ui.computed(a, "row-gap"), Some(Value::Float(3.0)));
    // and with one value, the number
    let ui = page(".a { display: flex; row-gap: 4px; column-gap: 4px }", false);
    let a = ui.find("a").unwrap();
    assert_eq!(ui.computed(a, "gap"), Some(Value::Float(4.0)));
}

#[test]
fn the_style_attribute_and_the_inspector() {
    // the style attribute's `padding` wins over a sheet's `padding-top`
    // (Chromium: `3px`, and `3px` for each side)
    for split in [false, true] {
        let mut ui = Ui::with_threads(1);
        let extra = if split { SPLIT } else { "" };
        let src = format!(r#"<link rel="preset" href="html"><style>{extra} .a {{ padding-top: 7px }}</style><body style="margin: 0"><div id="a" class="a" style="padding: 3px">x</div></body>"#);
        let root = ui.load_markup(&src).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        let a = ui.find("a").unwrap();
        assert_eq!(ui.computed_text(a, "padding").as_deref(), Some("3px"), "split: {split}");
        assert_eq!(ui.computed_text(a, "padding-top").as_deref(), Some("3px"), "split: {split}");
        // the inspector's computed style reads the same values
        let style = ui.computed_style(a);
        let padding = style.iter().find(|(n, _)| &**n == "padding").map(|(_, v)| v.as_str());
        assert_eq!(padding, Some("3 3 3 3"), "split: {split}");
    }
    let ui = page(".a { padding: 2px 10px } .b { padding-top: 7px }", true);
    let a = ui.find("a").unwrap();
    let style = ui.computed_style(a);
    assert_eq!(style.iter().find(|(n, _)| &**n == "padding").map(|(_, v)| v.as_str()), Some("7 10 2 10"));
}

#[test]
fn gap_overflow_and_place() {
    check(".a { display: flex; gap: 3px 5px }", &[("gap", "3px 5px"), ("row-gap", "3px"), ("column-gap", "5px")]);
    check(".a { display: flex; row-gap: 3px; column-gap: 3px }", &[("gap", "3px"), ("row-gap", "3px"), ("column-gap", "3px")]);
    check(".a { display: flex; gap: 3px } .b { column-gap: 5px }", &[("gap", "3px 5px"), ("row-gap", "3px"), ("column-gap", "5px")]);
    check(".a { overflow: hidden auto }", &[("overflow", "hidden auto"), ("overflow-x", "hidden"), ("overflow-y", "auto")]);
    check(".a { overflow-x: hidden; overflow-y: hidden }", &[("overflow", "hidden"), ("overflow-x", "hidden")]);
    check(".a { overflow: hidden } .b { overflow-y: scroll }", &[("overflow", "hidden scroll"), ("overflow-x", "hidden"), ("overflow-y", "scroll")]);
    check("", &[("overflow", "visible"), ("overflow-y", "visible")]);
    check(".a { place-items: center }", &[("place-items", "center"), ("align-items", "center"), ("justify-items", "center")]);
    check(".a { align-items: center; justify-items: center }", &[("place-items", "center")]);
    check(".a { place-content: center }", &[("place-content", "center"), ("align-content", "center"), ("justify-content", "center")]);
    check(".a { overscroll-behavior: contain none }", &[("overscroll-behavior", "contain none"), ("overscroll-behavior-x", "contain"), ("overscroll-behavior-y", "none")]);
    check(".a { overscroll-behavior: contain }", &[("overscroll-behavior", "contain")]);
    check(".a { scroll-padding: 1px 2px }", &[("scroll-padding", "1px 2px"), ("scroll-padding-top", "1px"), ("scroll-padding-right", "2px")]);
    check(".a { scroll-margin: 1px 2px }", &[("scroll-margin", "1px 2px"), ("scroll-margin-top", "1px"), ("scroll-margin-right", "2px")]);
    check("", &[("scroll-margin", "0px")]);
    done();
}

#[test]
fn border_sides() {
    let solid = "border-style: solid;";
    check(&format!(".a {{ {solid} border-width: 1px 2px }}"), &[("border-width", "1px 2px"), ("border-top-width", "1px"), ("border-right-width", "2px"), ("border-bottom-width", "1px"), ("border-left-width", "2px")]);
    check(&format!(".a {{ {solid} border-top-width: 1px; border-right-width: 2px; border-bottom-width: 1px; border-left-width: 2px }}"), &[("border-width", "1px 2px")]);
    check(&format!(".a {{ {solid} border-width: 3px }} .b {{ border-left-width: 1px }}"), &[("border-width", "3px 3px 3px 1px"), ("border-top-width", "3px"), ("border-left-width", "1px")]);
    check(".a { border-style: solid dashed }", &[("border-style", "solid dashed"), ("border-top-style", "solid"), ("border-right-style", "dashed")]);
    check(".a { border-top-style: solid; border-right-style: solid; border-bottom-style: solid; border-left-style: solid }", &[("border-style", "solid"), ("border-left-style", "solid")]);
    check(".a { border-style: solid } .b { border-top-style: dotted }", &[("border-style", "dotted solid solid"), ("border-top-style", "dotted"), ("border-right-style", "solid")]);
    // (Chromium: `none`. renderfi's first border style is `solid`: a border
    // with a width and no style is drawn solid)
    check("", &[("border-style", "solid"), ("border-top-style", "solid")]);
    check(".a { border-color: red blue }", &[("border-color", "rgb(255, 0, 0) rgb(0, 0, 255)"), ("border-top-color", "rgb(255, 0, 0)"), ("border-right-color", "rgb(0, 0, 255)")]);
    check(".a { border-top-color: red; border-right-color: red; border-bottom-color: red; border-left-color: red }", &[("border-color", "rgb(255, 0, 0)")]);
    check(".a { border-color: red } .b { border-top-color: blue }", &[("border-color", "rgb(0, 0, 255) rgb(255, 0, 0) rgb(255, 0, 0)"), ("border-top-color", "rgb(0, 0, 255)"), ("border-left-color", "rgb(255, 0, 0)")]);
    check(".a { border-color: rgba(0, 0, 0, 0.5) }", &[("border-color", "rgba(0, 0, 0, 0.5)")]);
    check("", &[("border-color", "rgb(255, 0, 0)"), ("border-top-color", "rgb(255, 0, 0)")]);
    check(".a { border-radius: 4px 8px }", &[("border-radius", "4px 8px"), ("border-top-left-radius", "4px"), ("border-top-right-radius", "8px")]);
    check(".a { border-top-left-radius: 4px; border-top-right-radius: 4px; border-bottom-right-radius: 4px; border-bottom-left-radius: 4px }", &[("border-radius", "4px")]);
    check(".a { border-radius: 4px } .b { border-top-left-radius: 2px 6px }", &[("border-radius", "2px 4px 4px / 6px 4px 4px"), ("border-top-left-radius", "2px 6px"), ("border-top-right-radius", "4px")]);
    check(".a { border-radius: 4px / 2px }", &[("border-radius", "4px / 2px"), ("border-top-left-radius", "4px 2px")]);
    check("", &[("border-radius", "0px"), ("border-top-left-radius", "0px")]);
    done();
}

#[test]
fn border_and_outline() {
    let all = [("border", "2px dashed rgb(0, 0, 255)"), ("border-top", "2px dashed rgb(0, 0, 255)"), ("border-right", "2px dashed rgb(0, 0, 255)"), ("border-width", "2px"), ("border-style", "dashed"), ("border-color", "rgb(0, 0, 255)")];
    check(".a { border: 2px dashed blue }", &all);
    check(".a { border-width: 2px; border-style: dashed; border-color: blue }", &all);
    check(".a { border: 2px dashed blue } .b { border-top-color: red }", &[("border", ""), ("border-top", "2px dashed rgb(255, 0, 0)"), ("border-right", "2px dashed rgb(0, 0, 255)"), ("border-color", "rgb(255, 0, 0) rgb(0, 0, 255) rgb(0, 0, 255)")]);
    check(".a { border: 2px dashed }", &[("border", "2px dashed rgb(255, 0, 0)")]);
    // (Chromium: border-bottom `0px none rgb(255, 0, 0)`; see `border_sides`)
    check(".a { border-top: 1px solid blue }", &[("border", ""), ("border-top", "1px solid rgb(0, 0, 255)"), ("border-bottom", "0px solid rgb(255, 0, 0)")]);
    // (Chromium: `0px none rgb(255, 0, 0)`; see `border_sides`)
    check("", &[("border", "0px solid rgb(255, 0, 0)")]);
    let outline = [("outline", "rgb(0, 0, 255) dashed 2px"), ("outline-width", "2px"), ("outline-style", "dashed"), ("outline-color", "rgb(0, 0, 255)")];
    check(".a { outline: 2px dashed blue }", &outline);
    check(".a { outline-width: 2px; outline-style: dashed; outline-color: blue }", &outline);
    check(".a { outline: 2px dashed blue } .b { outline-width: 3px }", &[("outline", "rgb(0, 0, 255) dashed 3px"), ("outline-width", "3px")]);
    done();
}

#[test]
fn flex_grid_and_columns() {
    check(".a { flex: 1 }", &[("flex", "1 1 0%"), ("flex-grow", "1"), ("flex-shrink", "1"), ("flex-basis", "0%")]);
    check(".a { flex-grow: 2; flex-shrink: 0; flex-basis: 10px }", &[("flex", "2 0 10px")]);
    check(".a { flex: 1 } .b { flex-basis: auto }", &[("flex", "1 1 auto"), ("flex-basis", "auto")]);
    check(".a { flex: none }", &[("flex", "0 0 auto")]);
    check("", &[("flex", "0 1 auto")]);
    check(".a { display: flex; flex-flow: column wrap }", &[("flex-flow", "column wrap"), ("flex-direction", "column"), ("flex-wrap", "wrap")]);
    check(".a { flex-direction: column }", &[("flex-flow", "column nowrap")]);
    check("", &[("flex-flow", "row nowrap")]);
    check(".a { grid-area: 1 / 2 / 3 / 4 }", &[("grid-area", "1 / 2 / 3 / 4"), ("grid-row", "1 / 3"), ("grid-column", "2 / 4"), ("grid-row-start", "1"), ("grid-column-end", "4")]);
    check(".a { grid-row-start: 1; grid-row-end: 3 }", &[("grid-area", "1 / auto / 3"), ("grid-row", "1 / 3"), ("grid-column", "auto")]);
    check(".a { grid-row: 1 / 3 } .b { grid-column-start: 2 }", &[("grid-area", "1 / 2 / 3"), ("grid-row", "1 / 3"), ("grid-column", "2"), ("grid-column-start", "2"), ("grid-column-end", "auto")]);
    check(".a { grid-area: 1 / 2 }", &[("grid-area", "1 / 2"), ("grid-row", "1"), ("grid-column", "2")]);
    check("", &[("grid-area", "auto"), ("grid-row", "auto"), ("grid-row-start", "auto")]);
    check(".a { grid-template: 10px 20px / 30px 40px }", &[("grid-template", "10px 20px / 30px 40px"), ("grid-template-rows", "10px 20px"), ("grid-template-columns", "30px 40px")]);
    check(".a { grid-template-columns: 30px 40px }", &[("grid-template", "none / 30px 40px"), ("grid-template-rows", "none")]);
    check("", &[("grid-template", "none")]);
    check(".a { columns: 100px 3 }", &[("columns", "100px 3"), ("column-width", "100px"), ("column-count", "3")]);
    check(".a { column-count: 3 }", &[("columns", "3"), ("column-width", "auto")]);
    check("", &[("columns", "auto"), ("column-count", "auto")]);
    done();
}

#[test]
fn text_font_and_lists() {
    check(".a { text-decoration: underline dotted blue }", &[("text-decoration", "underline dotted rgb(0, 0, 255)"), ("text-decoration-line", "underline"), ("text-decoration-style", "dotted"), ("text-decoration-color", "rgb(0, 0, 255)")]);
    check(".a { text-decoration-line: underline }", &[("text-decoration", "underline"), ("text-decoration-style", "solid"), ("text-decoration-color", "rgb(255, 0, 0)")]);
    check(".a { text-decoration: underline } .b { text-decoration-color: blue }", &[("text-decoration", "underline rgb(0, 0, 255)")]);
    check("", &[("text-decoration", "none")]);
    let font = [("font", "italic 700 20px / 30px Arial"), ("font-style", "italic"), ("font-weight", "700"), ("font-size", "20px"), ("line-height", "30px"), ("font-family", "Arial")];
    check(".a { font: italic bold 20px/30px Arial }", &font);
    check(".a { font-style: italic; font-weight: 700; font-size: 20px; line-height: 30px; font-family: Arial }", &font);
    check(".a { font: 20px Arial } .b { font-weight: 300 }", &[("font", "300 20px Arial"), ("font-weight", "300"), ("line-height", "normal")]);
    check(".a { font: 20px Arial }", &[("font", "20px Arial"), ("font-style", "normal"), ("font-weight", "400")]);
    check(".a { font: small-caps 20px Arial }", &[("font", "small-caps 20px Arial")]);
    check(".a { list-style: square inside }", &[("list-style", "inside none square"), ("list-style-type", "square"), ("list-style-position", "inside")]);
    check(".a { list-style-type: square }", &[("list-style", "outside none square")]);
    check("", &[("list-style", "outside none disc")]);
    done();
}

#[test]
fn background_mask_and_motion() {
    let blue = "rgb(0, 0, 255) none repeat scroll 0% 0% / auto padding-box border-box";
    check(".a { background: blue }", &[("background", blue), ("background-color", "rgb(0, 0, 255)"), ("background-image", "none"), ("background-repeat", "repeat"), ("background-size", "auto")]);
    check(".a { background-color: blue }", &[("background", blue)]);
    check(".a { background: blue } .b { background-repeat: no-repeat }", &[("background", "rgb(0, 0, 255) none no-repeat scroll 0% 0% / auto padding-box border-box"), ("background-repeat", "no-repeat")]);
    check("", &[("background", "rgba(0, 0, 0, 0) none repeat scroll 0% 0% / auto padding-box border-box")]);
    check("", &[("mask", "none"), ("mask-image", "none")]);
    check(".a { transition: opacity 0.2s ease-in }", &[("transition", "opacity 0.2s ease-in"), ("transition-property", "opacity"), ("transition-duration", "0.2s"), ("transition-timing-function", "ease-in"), ("transition-delay", "0s")]);
    check(".a { transition-property: opacity; transition-duration: 0.2s }", &[("transition", "opacity 0.2s"), ("transition-timing-function", "ease")]);
    check(".a { transition: opacity 0.2s, color 1s linear 2s }", &[("transition", "opacity 0.2s, color 1s linear 2s"), ("transition-property", "opacity, color"), ("transition-duration", "0.2s, 1s"), ("transition-delay", "0s, 2s")]);
    check(".a { transition: opacity 200ms }", &[("transition", "opacity 0.2s"), ("transition-duration", "0.2s")]);
    check(".a { transition: all 1s }", &[("transition", "1s")]);
    check(".a { transition: opacity 0s ease 1s }", &[("transition", "opacity 0s 1s")]);
    check("", &[("transition", "all"), ("transition-property", "all"), ("transition-duration", "0s")]);
    check(".a { animation: spin 1s linear infinite }", &[("animation", "1s linear infinite spin"), ("animation-name", "spin"), ("animation-duration", "1s"), ("animation-iteration-count", "infinite")]);
    check(".a { animation-name: spin; animation-duration: 1s }", &[("animation", "1s spin")]);
    check(".a { animation: spin 1s, fade 2s 3 }", &[("animation", "1s spin, 2s 3 fade")]);
    check("", &[("animation", "none"), ("animation-name", "none")]);
    done();
}
