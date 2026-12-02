//! A shorthand and its longhands in the cascade, as on the web (gap 320):
//! the style attribute's `border-color` wins over a sheet's
//! `border-top-color`, also when a `border-top` somewhere in the sheets
//! makes the engine split `border` into its sides. Every order of
//! shorthand and longhand, physical and logical, in the sheet and in the
//! style attribute.

use renderfi::Ui;

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_8000;
const BLUE: u32 = 0xFF00_00FF;

/// The page with `css` as its sheet; `split` adds a rule that matches
/// nothing but declares `border-top` and `margin-top` (the sheets then
/// split `border` and `margin`).
fn page(css: &str, body: &str, split: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    let extra = if split { ".q { border-top: 1px solid red; margin-top: 1px }" } else { "" };
    let src = format!(r#"<link rel="preset" href="html"><style>{extra} {css}</style><body style="margin: 0; color: rgb(255, 0, 0)">{body}</body>"#);
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

/// The colors of the four sides (top, right, bottom, left) of `#id`.
fn sides(ui: &Ui, id: &str) -> [u32; 4] {
    let l = ui.layout(ui.find(id).unwrap()).unwrap();
    let all = l.style.paint.border_color;
    let deco = l.style.paint.deco.as_deref();
    [0, 1, 2, 3].map(|i| deco.and_then(|d| d.sides[i].color).unwrap_or(all))
}

fn each_split(css: &str, body: &str, id: &str, want: [u32; 4], what: &str) {
    for split in [false, true] {
        let ui = page(css, body, split);
        assert_eq!(sides(&ui, id), want, "{what} (split: {split})");
    }
}

#[test]
fn the_style_attributes_border_color_wins_over_the_sheets_sides() {
    let ring = ".r { border: 2px solid }";
    each_split(ring, r#"<div id="a" class="r" style="border-color: transparent"></div>"#, "a", [0; 4], "border-color over a split border");
    each_split(ring, r#"<div id="a" class="r" style="border-color: rgb(0, 0, 255)"></div>"#, "a", [BLUE; 4], "a color");
    // with var(): the declaration goes through the cascade
    each_split(ring, r#"<div id="a" class="r" style="--c: rgb(0, 0, 255); border-color: var(--c)"></div>"#, "a", [BLUE; 4], "var()");
    // the whole `border` in the style attribute
    each_split(".r { border-top-color: rgb(0, 0, 255) }", r#"<div id="a" class="r" style="border: 2px solid rgb(0, 128, 0)"></div>"#, "a", [GREEN; 4], "border over a sheet's side");
    // a logical side of the sheet
    each_split(".r { border: 2px solid; border-inline-start-color: rgb(0, 0, 255) }", r#"<div id="a" class="r" style="border-color: rgb(0, 128, 0)"></div>"#, "a", [GREEN; 4], "a logical side");
    // the sheet's `!important` side wins over the style attribute
    each_split(".r { border: 2px solid; border-top-color: rgb(0, 0, 255) !important }", r#"<div id="a" class="r" style="border-color: rgb(0, 128, 0)"></div>"#, "a", [BLUE, GREEN, GREEN, GREEN], "!important");
}

#[test]
fn shorthand_and_longhand_keep_their_order() {
    let ring = ".r { border: 2px solid }";
    // in the style attribute: the later one wins
    each_split(ring, r#"<div id="a" class="r" style="border-color: rgb(0, 128, 0); border-top-color: rgb(0, 0, 255)"></div>"#, "a", [BLUE, GREEN, GREEN, GREEN], "longhand after shorthand");
    each_split(ring, r#"<div id="a" class="r" style="border-top-color: rgb(0, 0, 255); border-color: rgb(0, 128, 0)"></div>"#, "a", [GREEN; 4], "shorthand after longhand");
    each_split(ring, r#"<div id="a" class="r" style="border-inline-start-color: rgb(0, 0, 255); border-color: rgb(0, 128, 0)"></div>"#, "a", [GREEN; 4], "shorthand after a logical longhand");
    // in a sheet: the later declaration wins, and a more specific rule
    each_split(".r { border: 2px solid; border-color: rgb(0, 128, 0); border-top-color: rgb(0, 0, 255) }", r#"<div id="a" class="r"></div>"#, "a", [BLUE, GREEN, GREEN, GREEN], "sheet: longhand after shorthand");
    each_split(".r { border: 2px solid; border-top-color: rgb(0, 0, 255); border-color: rgb(0, 128, 0) }", r#"<div id="a" class="r"></div>"#, "a", [GREEN; 4], "sheet: shorthand after longhand");
    each_split(".r { border: 2px solid rgb(0, 128, 0) } div.r { border-top: 2px solid rgb(0, 0, 255) }", r#"<div id="a" class="r"></div>"#, "a", [BLUE, GREEN, GREEN, GREEN], "sheet: border-top in a later rule");
    // the text color when nothing names one
    each_split(ring, r#"<div id="a" class="r"></div>"#, "a", [RED; 4], "currentcolor");
}

#[test]
fn the_style_attributes_margin_wins_over_the_sheets_side() {
    for split in [false, true] {
        let ui = page(".m { margin-top: 30px; height: 10px }", r#"<div id="a" class="m" style="margin: 0"></div>"#, split);
        assert_eq!(ui.layout(ui.find("a").unwrap()).unwrap().rect.y, 0.0, "split: {split}");
    }
}
