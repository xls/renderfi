//! Markup as React writes it loads: `var()` and the math functions in a
//! `style` attribute, HTML boolean attributes, and SVG presentation
//! attributes with `var()`. A value that cannot be read never fails an
//! HTML page: it is left out with a warning.

use crate::{NodeId, Ui};
use rf_layout::Dimension::{Auto, Px};

fn load(src: &str) -> (Ui, Vec<String>) {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    (ui, w)
}

fn id(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no #{id}"))
}

fn padding(ui: &Ui, n: &str) -> [rf_layout::Dimension; 4] {
    let p = ui.layout(id(ui, n)).unwrap().style.layout.padding;
    [p.top, p.right, p.bottom, p.left]
}

fn color(ui: &Ui, n: &str) -> u32 {
    ui.layout(id(ui, n)).unwrap().style.text.color
}

fn background(ui: &Ui, n: &str) -> u32 {
    ui.layout(id(ui, n)).unwrap().style.paint.background
}

fn rect(ui: &Ui, n: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(id(ui, n)).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn var_in_a_style_attribute_the_minimal_case() {
    let (ui, w) = load(r#"<link rel="preset" href="html"><div><div id="d" style="--a: 10px; padding: var(--a); color: rgb(var(--c, 255 0 0))"><span id="t">x</span></div></div>"#);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(padding(&ui, "d"), [Px(10.0); 4]);
    assert_eq!(color(&ui, "d"), 0xffff_0000);
    let (dx, dy, _, dh) = rect(&ui, "d");
    let (tx, ty, _, th) = rect(&ui, "t");
    assert_eq!((tx - dx, ty - dy), (10.0, 10.0), "the text is inside the padding");
    assert_eq!(dh, th + 20.0);
}

const ROOT_VARS: &str = r#"<link rel="preset" href="html"><style>
    :root { --r-pill: 999px; --surface2: 10 20 30; --t-xs: 12px; --t-xl: 24px; --space-2: 8px; --gutter: 16px; --text: 1 2 3; --bg: 4 5 6; --w: 100px }
    .cap { max-width: 50px; max-height: 20px; letter-spacing: 3px; word-spacing: 4px; line-height: 3 }
    #imp { color: rgb(0 0 255) !important }
  </style>"#;

#[test]
fn var_and_the_math_functions_in_every_property_of_a_style_attribute() {
    let (ui, w) = load(&format!(
        r#"{ROOT_VARS}<div>
          <div id="pill" style="position: absolute; border-radius: var(--r-pill); background: rgb(var(--surface2))">a</div>
          <div id="xs" style="font-size: max(var(--t-xs), 14px)">a</div>
          <div id="xl" style="font-size: var(--t-xl)">a</div>
          <div style="display: flex; gap: var(--space-2)"><div id="g1" style="width: 10px; height: 5px"></div><div id="g2" style="width: 10px; height: 5px"></div></div>
          <div id="pad" style="padding: 2px var(--gutter) 10px">a</div>
          <div id="pick" style="background: var(--pick, rgb(var(--text))); color: var(--pickInk, rgb(var(--bg)))">a</div>
          <div id="picked" style="--pick: rgb(0 128 0); --pickInk: #fff; background: var(--pick, rgb(var(--text))); color: var(--pickInk, rgb(var(--bg)))">a</div>
          <div id="clamp" style="width: clamp(10px, var(--w), 40px); height: calc(var(--space-2) * 2)"></div>
          <div id="env" style="padding-top: calc(env(safe-area-inset-top) + 3px)">a</div>
          <div id="imp" style="color: rgb(var(--text)) !important">a</div>
          <div id="none" class="cap" style="position: absolute; max-width: none; max-height: none; min-width: 0px; letter-spacing: normal; word-spacing: normal; line-height: normal">a</div>
        </div>"#
    ));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(background(&ui, "pill"), 0xff0a_141e);
    assert_eq!(ui.layout(id(&ui, "pill")).unwrap().style.paint.radii()[0], [999.0, 999.0]);
    assert_eq!(ui.layout(id(&ui, "xs")).unwrap().style.text.font_size, 14.0);
    assert_eq!(ui.layout(id(&ui, "xl")).unwrap().style.text.font_size, 24.0);
    assert_eq!(rect(&ui, "g2").0 - rect(&ui, "g1").0, 18.0, "a gap of 8px");
    assert_eq!(padding(&ui, "pad"), [Px(2.0), Px(16.0), Px(10.0), Px(16.0)]);
    assert_eq!((background(&ui, "pick"), color(&ui, "pick")), (0xff01_0203, 0xff04_0506), "the nested fallbacks");
    assert_eq!((background(&ui, "picked"), color(&ui, "picked")), (0xff00_8000, 0xffff_ffff), "custom properties of the same attribute");
    assert_eq!((rect(&ui, "clamp").2, rect(&ui, "clamp").3), (40.0, 16.0));
    assert_eq!(padding(&ui, "env")[0], Px(3.0));
    assert_eq!(color(&ui, "imp"), 0xff01_0203, "!important in the style attribute beats an !important rule");
    let none = ui.layout(id(&ui, "none")).unwrap();
    assert_eq!((none.style.layout.max_size.width, none.style.layout.max_size.height), (Auto, Auto), "max-width: none");
    assert_eq!(none.style.text.letter_spacing, 0.0, "letter-spacing: normal");
    assert_eq!(none.style.text.line_height, ui.layout(id(&ui, "xs")).unwrap().style.text.line_height, "line-height: normal");
}

/// `max-width: none` and `letter-spacing: normal` in a sheet too.
#[test]
fn none_and_normal_in_a_sheet() {
    let (ui, w) = load(&format!(r#"{ROOT_VARS}<style>.off {{ max-width: none; letter-spacing: normal; word-spacing: normal; line-height: normal }}</style><div><div id="n" class="cap off">a</div></div>"#));
    assert!(w.is_empty(), "{w:?}");
    let n = ui.layout(id(&ui, "n")).unwrap();
    assert_eq!((n.style.layout.max_size.width, n.style.layout.max_size.height), (Auto, Px(20.0)));
    assert_eq!(n.style.text.letter_spacing, 0.0);
}

/// A style that changes at runtime (`set_style`, a binding into `style`)
/// with and without `var()`: the same result as a page loaded with the
/// last style.
#[test]
fn a_style_with_var_changes_at_runtime() {
    let page = |style: &str| format!(r#"<link rel="preset" href="html"><style>:root {{ --a: 6px; --c: 0 0 255 }}</style><div id="d" style="{style}">x</div>"#);
    let (mut ui, _) = load(&page("padding: var(--a); color: rgb(var(--c))"));
    let d = id(&ui, "d");
    assert_eq!((padding(&ui, "d"), color(&ui, "d")), ([Px(6.0); 4], 0xff00_00ff));
    ui.set_style(d, "padding: 4px; color: red").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((padding(&ui, "d"), color(&ui, "d")), ([Px(4.0); 4], 0xffff_0000), "plain values replace the var() ones");
    ui.set_style(d, "padding: 1px var(--a); color: rgb(var(--c))").unwrap();
    ui.update(400.0, 300.0);
    let (full, _) = load(&page("padding: 1px var(--a); color: rgb(var(--c))"));
    assert_eq!((padding(&ui, "d"), color(&ui, "d")), (padding(&full, "d"), color(&full, "d")));
    assert_eq!(padding(&ui, "d"), [Px(1.0), Px(6.0), Px(1.0), Px(6.0)]);
    assert_eq!(rect(&ui, "d"), rect(&full, "d"), "incremental equals full");

    // a binding into style
    let mut ui = Ui::with_threads(1);
    ui.set_data("css", "padding: var(--a)");
    let root = ui.load_markup(r#"<link rel="preset" href="html"><style>:root { --a: 6px }</style><div id="d" style={css}>x</div>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(padding(&ui, "d"), [Px(6.0); 4]);
    ui.set_data("css", "--a: 9px; padding: var(--a) 0");
    ui.update(400.0, 300.0);
    assert_eq!(padding(&ui, "d"), [Px(9.0), Px(0.0), Px(9.0), Px(0.0)]);
    assert!(ui.take_warnings().is_empty());
}

/// Without the HTML preset `var()` in `style` works too (RFML).
#[test]
fn var_in_the_style_of_rfml() {
    let (ui, w) = load(r#"<box style="--a: 7px; flex-direction: column"><box id="d" style="padding: var(--a) 0; background-color: rgb(var(--c, 0 255 0))"/></box>"#);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(padding(&ui, "d"), [Px(7.0), Px(0.0), Px(7.0), Px(0.0)]);
    assert_eq!(background(&ui, "d"), 0xff00_ff00);
}

#[test]
fn html_boolean_attributes_with_an_empty_value_or_their_name_are_true() {
    let (ui, w) = load(
        r#"<link rel="preset" href="html"><div>
          <div id="inert" inert="">a</div>
          <div id="inert2" inert="inert">a</div>
          <div id="hidden" hidden="">a</div>
          <div id="hidden2" hidden="hidden">a</div>
          <details id="det" open=""><summary>s</summary><p id="body">b</p></details>
          <button id="btn" disabled="">b</button>
          <button id="btn2" disabled="disabled">b</button>
          <button id="btn3" disabled="false">b</button>
        </div>"#,
    );
    assert!(w.is_empty(), "{w:?}");
    let get = |n: &str, p: &str| ui.get(id(&ui, n), p).unwrap();
    assert_eq!((get("inert", "inert"), get("inert2", "inert")), (true.into(), true.into()));
    assert!(ui.layout(id(&ui, "hidden")).is_none_or(|l| l.rect.height == 0.0));
    assert!(ui.layout(id(&ui, "hidden2")).is_none_or(|l| l.rect.height == 0.0));
    assert_eq!(get("det", "open"), true.into());
    assert!(rect(&ui, "body").3 > 0.0, "the details are open");
    assert_eq!((get("btn", "disabled"), get("btn2", "disabled"), get("btn3", "disabled")), (true.into(), true.into(), false.into()));
}

#[test]
fn an_svg_takes_var_in_its_color() {
    let (ui, w) = load(
        r#"<link rel="preset" href="html"><style>:root { --bg: 1 2 3 } .blue { color: blue }</style><div>
          <svg id="s" color="rgb(var(--bg))" fill="currentColor" viewBox="0 0 10 10" width="10" height="10"><path d="M0 0H10V10z"/></svg>
          <svg id="o" class="blue" color="rgb(var(--bg))" viewBox="0 0 10 10" width="10" height="10"><path d="M0 0H10V10z" stroke="var(--x, red)"/></svg>
        </div>"#,
    );
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(color(&ui, "s"), 0xff01_0203);
    assert_eq!(color(&ui, "o"), 0xff00_00ff, "the page's CSS wins over the attribute");
}

/// A messy page as a React app writes it: every case above, attributes the
/// engine does not know, data-* and aria-*, React's booleans and values
/// that cannot be read. It loads; what cannot be read is a warning.
#[test]
fn a_messy_react_page_loads() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html"><style>:root { --surface2: 10 20 30; --bg: 4 5 6 }</style>
        <div id="app" data-reactroot="" data-testid="app" aria-hidden="false" class="app" style="position: absolute; inset: 0; max-width: none; max-height: none; min-width: 0px; letter-spacing: normal; background: rgb(var(--surface2))">
          <div inert="" draggable="false" spellcheck="false" tabindex="-1" translate="no" foo="bar" style="color: bogus; width: 10px; ; nonsense; zoom: 2; padding: 2px var(--gutter) 10px">x</div>
          <div tabindex="nope" width="wide" aria-label="a" aria-expanded="false" role="presentation" hidden="">y</div>
          <button type="button" disabled="" aria-pressed="false" autofocus="">b</button>
          <svg color="rgb(var(--bg))" fill="currentColor" viewBox="0 0 24 24" aria-hidden="true" focusable="false" xmlns="http://www.w3.org/2000/svg" stroke-width="2"><path d="M0 0L24 24" stroke="var(--x, red)"/></svg>
          <details open=""><summary>s</summary>z</details>
        </div>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("'color: bogus'"), "{w}");
    assert!(w.contains("'nonsense'"), "{w}");
    assert_eq!(background(&ui, "app"), 0xff0a_141e);
    assert_eq!(ui.layout(id(&ui, "app")).unwrap().style.layout.max_size.width, Auto);
}
