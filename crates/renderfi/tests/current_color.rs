//! `currentColor` in the color values, and the CSS start value of
//! `border-color` (`currentColor`): a border without a color has the
//! text color, as in Chromium.

use renderfi::{Input, Ui};

const RED: u32 = 0xFFFF_0000;
const CLEAR: u32 = 0;

/// The probe of a React port (`probes/current-color.rfml`): eight boxes
/// with red text.
const PROBE: &str = r#"<link rel="preset" href="html">
<body style="background: black; color: white; padding: 10px; display: flex; gap: 10px">
  <style>
    span, div { display: inline-block; width: 20px; height: 20px; color: red; }
    .a { border: 2px solid currentColor; }
    .b { border: 2px solid currentColor; border-top-color: transparent; }
    .c { border: 2px solid; border-color: currentColor; }
    .d { outline: 2px solid currentColor; }
    .e { background: currentColor; }
    .g { border: 2px solid; }
    .h { border-width: 2px; border-style: solid; border-top-color: transparent; }
    .f { border: 2px solid currentcolor; border-top-color: transparent; }
    .i { border: 2px solid green; color: blue }
    .i:hover { border: 3px solid }
    .s { box-shadow: 1px 1px; text-shadow: 1px 1px; }
    .t { box-shadow: 1px 1px currentColor, 2px 2px blue; }
  </style>
  <div id="a" class="a"></div><div id="b" class="b"></div><div id="c" class="c"></div><div id="d" class="d"></div><div id="e" class="e"></div><div id="f" class="f"></div><div id="g" class="g"></div><div id="h" class="h"></div><div id="i" class="i"></div><div id="s" class="s"></div><div id="t" class="t"></div>
</body>"#;

fn ui(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 100.0);
    ui
}

/// The colors of the four sides (top, right, bottom, left) and the widths.
fn sides(ui: &Ui, id: &str) -> ([u32; 4], [f32; 4]) {
    let s = ui.layout(ui.find(id).unwrap()).unwrap().style.paint.border_sides();
    (s.map(|s| s.1), s.map(|s| s.0))
}

#[test]
fn a_border_without_a_color_has_the_text_color() {
    let mut ui = ui(PROBE);
    let warnings = ui.take_warnings();
    assert!(!warnings.iter().any(|w| w.contains("not a color")), "{warnings:?}");
    for id in ["a", "c", "g"] {
        assert_eq!(sides(&ui, id), ([RED; 4], [2.0; 4]), "{id}");
    }
    // a spinner: the top side is transparent, the others are drawn
    for id in ["b", "f", "h"] {
        assert_eq!(sides(&ui, id), ([CLEAR, RED, RED, RED], [2.0; 4]), "{id}");
    }
    let l = ui.layout(ui.find("d").unwrap()).unwrap();
    let outline = &l.style.paint.deco.as_ref().unwrap().outline;
    assert_eq!(outline.width, 2.0);
    assert!(outline.color == RED || outline.color == CLEAR, "the outline has the text color");
    assert_eq!(ui.layout(ui.find("e").unwrap()).unwrap().style.paint.background, RED);
}

#[test]
fn a_shadow_without_a_color_has_the_text_color() {
    let ui = ui(PROBE);
    let l = ui.layout(ui.find("s").unwrap()).unwrap();
    assert_eq!(l.style.paint.deco.as_ref().unwrap().shadows[0].color, RED);
    assert_eq!(l.style.text.shadows.list()[0].color, RED);
    let l = ui.layout(ui.find("t").unwrap()).unwrap();
    let colors: Vec<u32> = l.style.paint.deco.as_ref().unwrap().shadows.iter().map(|s| s.color).collect();
    assert_eq!(colors, [RED, 0xFF00_00FF]);
}

#[test]
fn the_border_shorthand_without_a_color_sets_the_text_color() {
    let mut ui = ui(PROBE);
    let i = ui.find("i").unwrap();
    assert_eq!(sides(&ui, "i"), ([0xFF00_8000; 4], [2.0; 4]));
    // `border: 3px solid` in a later rule: the color is the text color
    // again, not the green of the rule before
    let r = ui.layout(i).unwrap().rect;
    ui.input(Input::PointerMove { x: r.x + 5.0, y: r.y + 5.0 });
    ui.update(600.0, 100.0);
    assert_eq!(sides(&ui, "i"), ([0xFF00_00FF; 4], [3.0; 4]));
}

#[test]
fn the_border_follows_a_change_of_the_color() {
    let markup = r#"<box id="r" style="color: red"><box id="x" style="width: 20; height: 20; border-width: 2"/></box>"#;
    let mut ui = ui(markup);
    assert_eq!(sides(&ui, "x").0, [RED; 4]);
    let r = ui.find("r").unwrap();
    ui.set_style(r, "color: blue").unwrap();
    ui.update(600.0, 100.0);
    assert_eq!(sides(&ui, "x").0, [0xFF00_00FF; 4], "the inherited color changed");
    let x = ui.find("x").unwrap();
    ui.set_style(x, "color: #0f0").unwrap();
    ui.update(600.0, 100.0);
    assert_eq!(sides(&ui, "x").0, [0xFF00_FF00; 4], "the own color changed");
}

#[test]
fn the_border_follows_a_transition_of_the_color() {
    let markup = r#"<box id="x" style="width: 20; height: 20; border-width: 2; color: #000; transition: color 1s linear"/>"#;
    let mut ui = ui(markup);
    let x = ui.find("x").unwrap();
    ui.set_time(0.0);
    ui.update(600.0, 100.0);
    ui.set_style(x, "color: #fff").unwrap();
    ui.update(600.0, 100.0);
    ui.set_time(0.5);
    ui.update(600.0, 100.0);
    let l = ui.layout(x).unwrap();
    let text = l.style.text.color;
    assert!(text != 0xFF00_0000 && text != 0xFFFF_FFFF, "the color is between: {text:08x}");
    assert_eq!(sides(&ui, "x").0, [text; 4], "the border has the color of the text on the way");
}
