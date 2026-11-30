//! Valid CSS that web pages write and a port met: the shorthands in a
//! `style` attribute and in `Ui::set_style`, keywords like `none` and
//! `normal`, shorthands in `transition`, and `transition: visibility`.
//! None of it may give a warning, and each must do what Chromium does.

use renderfi::Ui;

fn load(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

#[track_caller]
fn no_warnings(ui: &mut Ui) {
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:#?}");
    let e = ui.take_errors();
    assert!(e.is_empty(), "{e:#?}");
}

#[test]
fn shorthands_work_in_a_style_attribute_and_in_set_style() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
<div>
  <div id="m" style="width: 22px; height: 22px; background: red; mask: url(&quot;/icons/a.svg&quot;) center / contain no-repeat"></div>
  <div id="s"></div>
</div>"#,
    );
    no_warnings(&mut ui);
    let m = ui.find("m").unwrap();
    assert_eq!(ui.layout(m).unwrap().style.paint.effects.as_ref().map_or(0, |e| e.masks.len()), 1, "the mask is set");
    let s = ui.find("s").unwrap();
    for decls in [
        "mask: linear-gradient(black, transparent)",
        "mask: url(a.png) center / contain no-repeat",
        "-webkit-mask: url(a.png) no-repeat",
        "mask-border: url(a.png) 30 round",
        "border-image: linear-gradient(red, blue) 1",
        "offset: path('M0 0 L100 0') 50%",
        "font: italic bold 14px/1.5 sans-serif",
        "grid-template: auto 1fr / 100px 1fr",
        "flex: 1 1 auto",
        "place-items: center",
        "inset: 0",
        "text-decoration: underline dotted red",
        "list-style: none",
        "columns: 2 100px",
        "border-block: 1px solid red",
        "outline: 2px solid currentColor",
        "background: url(a.png) center / cover no-repeat, red",
    ] {
        ui.set_style(s, decls).unwrap_or_else(|e| panic!("{decls}: {e}"));
        ui.update(400.0, 300.0);
        no_warnings(&mut ui);
    }
}

/// A React port writes `style={{ mask }}`: an expression that makes the
/// style text, with quotes in the url.
#[test]
fn a_shorthand_in_a_bound_style() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html">
<div><div id="m" style={"width: 22px; height: 22px; background: red; mask: " + sign}></div></div>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_data("sign", r#"url("/icons/signs/pisces.svg") center / contain no-repeat"#);
    ui.update(400.0, 300.0);
    no_warnings(&mut ui);
    let m = ui.find("m").unwrap();
    assert_eq!(ui.layout(m).unwrap().style.paint.effects.as_ref().map_or(0, |e| e.masks.len()), 1, "the mask is set");
    assert_eq!(ui.layout(m).unwrap().rect.width, 22.0);
}

#[test]
fn none_and_normal_are_read() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
<div style="width: 300px">
  <style>
    .a { max-width: none; max-height: none; letter-spacing: normal; word-spacing: normal }
    .b { width: 100px; max-width: 50px }
    .b.c { max-width: none }
  </style>
  <div id="a" class="a" style="max-width: none; max-height: none; letter-spacing: normal">x</div>
  <div id="b" class="b c">y</div>
</div>"#,
    );
    no_warnings(&mut ui);
    assert_eq!(ui.layout(ui.find("b").unwrap()).unwrap().rect.width, 100.0, "max-width: none takes the limit away");
    let a = ui.find("a").unwrap();
    ui.set_style(a, "max-width: none; max-height: none; letter-spacing: normal").unwrap();
    ui.update(400.0, 300.0);
    no_warnings(&mut ui);
}

#[test]
fn current_color_is_read_wherever_a_color_is() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
<div style="color: red">
  <style>
    .a { width: 20px; height: 20px; box-shadow: inset 0 0 0 1px currentColor; text-shadow: 0 1px CurrentColor;
         outline: 1px solid currentcolor; filter: drop-shadow(0 0 2px currentColor);
         background: linear-gradient(currentColor, transparent); border: 1px solid currentColor;
         column-rule: 1px solid currentColor; text-decoration: underline currentColor; caret-color: currentColor }
  </style>
  <div id="a" class="a">x</div>
</div>"#,
    );
    no_warnings(&mut ui);
    let l = ui.layout(ui.find("a").unwrap()).unwrap();
    let d = l.style.paint.deco.as_ref().unwrap();
    assert_eq!(d.shadows[0].color, 0xFFFF_0000);
    assert_eq!(l.style.paint.border_sides()[0].1, 0xFFFF_0000);
}

#[test]
fn a_webkit_gradient_in_a_mask_is_a_gradient() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
<div>
  <style>.m { width: 40px; height: 40px; background: red; -webkit-mask-image: -webkit-radial-gradient(rgb(0 0 0), rgb(0 0 0)) }</style>
  <div id="m" class="m"></div>
</div>"#,
    );
    no_warnings(&mut ui);
    let m = ui.find("m").unwrap();
    assert_eq!(ui.layout(m).unwrap().style.paint.effects.as_ref().map_or(0, |e| e.masks.len()), 1);
}

#[test]
fn a_shorthand_in_transition_moves_its_longhands() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
<div>
  <style>
    .t { width: 40px; height: 40px; background: #000; border: 2px solid #000;
         transition: background 1s cubic-bezier(.22,.8,.24,1), border-color 1s linear, padding 1s linear, inset 1s, font 1s, outline 1s, margin 1s }
    .t.on { background: #fff; padding: 10px }
  </style>
  <div id="t" class="t"></div>
</div>"#,
    );
    no_warnings(&mut ui);
    let t = ui.find("t").unwrap();
    ui.set(t, "class", "t on").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    no_warnings(&mut ui);
    let l = ui.layout(t).unwrap();
    let bg = l.style.paint.background;
    assert!(bg != 0xFF00_0000 && bg != 0xFFFF_FFFF, "the background moves: {bg:08x}");
    let rf_layout::Dimension::Px(pad) = l.style.layout.padding.left else { panic!("{:?}", l.style.layout.padding) };
    assert!(pad > 0.0 && pad < 10.0, "the padding moves: {pad}");
}

#[test]
fn visibility_stays_visible_while_it_transitions() {
    let mut ui = load(
        r#"<link rel="preset" href="html">
<div>
  <style>
    .p { width: 40px; height: 40px; opacity: 1; visibility: visible; transition: opacity 1s linear, visibility 1s }
    .p.off { opacity: 0; visibility: hidden }
  </style>
  <div id="p" class="p"><span id="k">text</span></div>
</div>"#,
    );
    no_warnings(&mut ui);
    let p = ui.find("p").unwrap();
    let hidden = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.text.hidden;
    ui.set(p, "class", "p off").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    no_warnings(&mut ui);
    assert!(!hidden(&ui, "p"), "visible while it fades");
    assert!(!hidden(&ui, "k"), "the child inherits the visible value");
    ui.set_time(1.1);
    ui.update(400.0, 300.0);
    ui.update(400.0, 300.0);
    assert!(hidden(&ui, "p"), "hidden at the end");
    assert!(hidden(&ui, "k"));
    // back: visible at once
    ui.set(p, "class", "p").unwrap();
    ui.update(400.0, 300.0);
    assert!(!hidden(&ui, "p"));
}
