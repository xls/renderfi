//! The HTML preset: every element of the HTML standard loads, with the
//! default display and styles of HTML's rendering section. The numbers
//! are Chromium's where they do not depend on the font.

use crate::*;

/// A page with every element of the HTML standard that an app can use,
/// and two that HTML does not know.
const ALL: &str = r##"<!DOCTYPE html>
<link rel="preset" href="html">
<html lang="en">
<head>
  <meta charset="utf-8"><title>All</title><base href="/">
  <link rel="icon" href="favicon.ico">
  <style>x-card { display: block }</style>
  <script type="application/ld+json">{"name": "x"}</script>
</head>
<body style="margin: 0; width: 400px">
  <header id="header">h</header><nav id="nav">n</nav><main id="main">m</main>
  <article id="article"><section id="section">s</section><aside id="aside">a</aside></article>
  <search id="search">s</search>
  <address id="address">Ana Smith</address>
  <hgroup id="hgroup"><h1>One</h1><h2>Two</h2><h3>3</h3><h4>4</h4><h5>5</h5><h6>6</h6><p>sub</p></hgroup>
  <footer id="footer">f</footer>
  <blockquote id="quote" cite="x">q</blockquote>
  <dl id="dl"><dt id="dt">term</dt><dd id="dd">definition</dd></dl>
  <figure id="figure"><figcaption>c</figcaption></figure>
  <hr id="hr">
  <menu id="menu"><li>a</li></menu><ol><li>b</li></ol><ul><li>c</li></ul>
  <pre>pre</pre>
  <div id="div">div</div>
  <p id="p">
    <a href="x">a</a> <abbr title="t">abbr</abbr> <b>b</b> <bdi>bdi</bdi> <bdo dir="rtl">bdo</bdo> line<br>break
    <cite id="cite">cite</cite> <code>code</code> <data value="1">data</data> <dfn>dfn</dfn> <em>em</em> <i>i</i>
    <kbd>kbd</kbd> <mark id="mark">mark</mark> <q>q</q> <ruby>漢<rp>(</rp><rt>kan</rt><rp>)</rp></ruby> <s>s</s>
    <samp>samp</samp> <small>small</small> <span>span</span> <strong>strong</strong> x<sub>sub</sub> x<sup>sup</sup>
    <time datetime="2026-12-01">time</time> <u>u</u> <var>var</var> long<wbr>word <ins>ins</ins> <del>del</del>
    <x-name id="x-name">custom</x-name> <blah>unknown</blah> <object data="x.pdf">fallback</object>
  </p>
  <picture><source srcset="pic.webp" type="image/webp"><img src="pic" alt="pic" width="10" height="10"></picture>
  <iframe id="iframe" src="https://example.com"></iframe> <embed id="embed" src="x.swf"></embed>
  <video></video><audio></audio>
  <video><track kind="captions" src="c.vtt"></video>
  <map name="m"><area shape="rect" coords="0,0,1,1" href="#"></map>
  <svg viewBox="0 0 10 10" width="10" height="10"><rect width="10" height="10"/></svg>
  <math><mi>x</mi></math>
  <canvas></canvas>
  <noscript id="noscript">Turn on JavaScript</noscript>
  <template id="template"><div>later</div></template>
  <slot id="slot">slot</slot>
  <x-card id="x-card"><div>a card</div></x-card>
  <table>
    <caption>cap</caption><colgroup><col span="2"></colgroup>
    <thead><tr><th>h</th><th>h</th></tr></thead>
    <tbody><tr><td>d</td><td>d</td></tr></tbody>
    <tfoot><tr><td>f</td><td>f</td></tr></tfoot>
  </table>
  <form>
    <fieldset><legend>legend</legend>
      <label>label <input type="text"></label>
      <input type="checkbox">
      <button>button</button>
      <select><optgroup label="g"><option>one</option></optgroup></select>
      <input list="dl1"><datalist id="dl1"><option value="x"></option></datalist>
      <textarea>text</textarea>
      <output>out</output>
      <progress value="1" max="2"></progress>
      <meter value="1"></meter>
    </fieldset>
  </form>
  <details><summary>summary</summary>details</details>
  <dialog>dialog</dialog>
</body>
</html>"##;

/// The warnings the page gives: what renderfi does not do, the elements
/// HTML does not know, and the form controls that need rf-widgets.
const EXPECTED: &[&str] = &[
    "<link rel=\"icon\"> is left out",
    "<script type=\"application/ld+json\">",
    "unknown element <x-name>",
    "unknown element <blah>",
    "unknown element <x-card>",
    "unknown element <math>",
    "<object> is not loaded",
    "<iframe> is an empty box",
    "<embed> is an empty box",
    "<video> is a placeholder",
    "<audio> is not played",
    "<map> does nothing",
    "<input type=\"checkbox\"> is the 'checkbox' widget",
    "<select> is the 'select' widget",
    "<option> needs the widgets",
    "<progress> is the 'progress' widget",
    "<meter> is the 'progress' widget",
    "<input list> shows no suggestions without rf-widgets",
    "no image named",
];

fn load(src: &str, w: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w, 2000.0);
    ui
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no #{name}"))
}

fn rect(ui: &Ui, name: &str) -> Rect {
    ui.layout(id(ui, name)).unwrap().rect
}

/// A computed value as text (a keyword is an atom).
fn computed(ui: &Ui, name: &str, prop: &str) -> Value {
    match ui.computed(id(ui, name), prop).unwrap_or_else(|| panic!("#{name} {prop}")) {
        Value::Atom(a) => Value::from(ui.context().atom_name(a).as_deref().unwrap_or("")),
        v => v,
    }
}

/// Every element loads: no error, and a warning only where one is due.
#[test]
fn every_element_of_html_loads() {
    let mut ui = load(ALL, 400.0);
    let warnings = ui.take_warnings();
    for w in &warnings {
        assert!(EXPECTED.iter().any(|e| w.contains(e)), "a warning that is not due: {w}\n{warnings:#?}");
    }
    for e in EXPECTED {
        assert!(warnings.iter().any(|w| w.contains(e)), "no warning '{e}': {warnings:#?}");
    }
    // the blocks of HTML fill the width
    for name in ["header", "nav", "main", "article", "section", "aside", "search", "address", "hgroup", "footer", "div", "x-card"] {
        assert_eq!(computed(&ui, name, "display"), Value::from("block"), "{name}");
        assert_eq!(rect(&ui, name).width, 400.0, "{name}");
    }
    // what a browser does not show
    for name in ["noscript", "template"] {
        assert_eq!(computed(&ui, name, "display"), Value::from("none"), "{name}");
    }
    assert_eq!(computed(&ui, "slot", "display"), Value::from("contents"));
    // an element HTML does not know is inline, in the paragraph's text
    let x = id(&ui, "x-name");
    assert!(ui.layout(x).unwrap().is_span, "x-name is a span");
    // an iframe is an empty box of 300 x 150 with a 2px border around it
    // (a content box, as in a browser)
    assert_eq!((rect(&ui, "iframe").width, rect(&ui, "iframe").height), (304.0, 154.0));
}

/// An unknown element in a page of RFML (no preset) is still an error:
/// renderfi's own markup has no HTML to be kind to, and a typo there
/// should stop the load.
#[test]
fn unknown_elements_without_the_preset_are_errors() {
    let mut ui = Ui::with_threads(1);
    let e = ui.load_markup("<box><x-foo/></box>").unwrap_err();
    assert!(e[0].message.contains("unknown element <x-foo>"), "{e:?}");
    // with the preset the same element loads, with a warning
    let mut ui = load("<link rel=\"preset\" href=\"html\">\n<div>a <x-foo>b</x-foo> c</div>", 400.0);
    let w = ui.take_warnings();
    assert!(w.len() == 1 && w[0].contains("2:8: unknown element <x-foo>; it is an inline element"), "{w:?}");
    // a later page with the element: the type is there now, no warning
    let root = ui.load_markup("<link rel=\"preset\" href=\"html\">\n<div><x-foo>b</x-foo></div>").unwrap();
    let _ = ui.destroy(root);
    assert!(ui.take_warnings().is_empty());
}

/// The address probe of a port (gap 80): a block as wide as the body's
/// content (Chromium 392 px), three lines with white-space: pre-line.
#[test]
fn address_is_a_block() {
    let ui = load(
        "<link rel=\"preset\" href=\"html\">
<body style=\"margin: 0; padding: 10px\">
  <address id=\"a\" style=\"white-space: pre-line; font-style: normal\">Ana Smith
12 High Street
Leeds LS1 4AB</address>
</body>",
        412.0,
    );
    let r = rect(&ui, "a");
    assert_eq!((r.x, r.y, r.width), (10.0, 10.0, 392.0));
    let t = ui.context().node(id(&ui, "a")).unwrap().children[0];
    assert_eq!(ui.layout(t).unwrap().text.as_ref().unwrap().lines.len(), 3);
}

/// The margins and borders of HTML's rendering section, as Chromium
/// lays them out (16 px font, body margin 0).
#[test]
fn default_margins_and_borders_match_chromium() {
    let ui = load(
        "<link rel=\"preset\" href=\"html\">
<body style=\"margin: 0\">
  <div id=\"top\" style=\"height: 10px\"></div>
  <blockquote id=\"bq\">quote</blockquote>
  <figure id=\"fig\">figure</figure>
  <dl id=\"dl\"><dt id=\"dt\">term</dt><dd id=\"dd\">definition</dd></dl>
  <hr id=\"hr\">
  <ul id=\"ul\"><li>a<ul id=\"inner\"><li>b</li></ul></li></ul>
  <menu id=\"menu\"><li id=\"mi\">c</li></menu>
</body>",
        400.0,
    );
    // blockquote and figure: 40 px at the sides, 1em above and below
    let (bq, fig) = (rect(&ui, "bq"), rect(&ui, "fig"));
    assert_eq!((bq.x, bq.y, bq.width), (40.0, 26.0, 320.0));
    assert_eq!((fig.x, fig.width), (40.0, 320.0));
    assert_eq!(fig.y, bq.y + bq.height + 16.0, "the margins collapse to 1em");
    // dd: 40 px in from its dl
    assert_eq!(rect(&ui, "dd").x, rect(&ui, "dl").x + 40.0);
    assert_eq!(rect(&ui, "dt").x, rect(&ui, "dl").x);
    // hr: two 1px borders and no content (2 px), 0.5em above and below, gray
    let hr = rect(&ui, "hr");
    assert_eq!((hr.x, hr.width, hr.height), (0.0, 400.0, 2.0));
    assert_eq!(hr.y, rect(&ui, "dl").y + rect(&ui, "dl").height + 16.0, "the dl's 1em wins over the hr's 0.5em");
    assert_eq!(rect(&ui, "ul").y, hr.y + 2.0 + 16.0);
    let l = ui.layout(id(&ui, "hr")).unwrap();
    assert_eq!((l.style.paint.border_width, l.style.paint.border_color), (1.0, 0xFF80_8080));
    // a list in a list has no margin above or below; a list is 40 px in
    assert_eq!(rect(&ui, "inner").x, 40.0, "in the li, in the padding of the outer list");
    let ul = rect(&ui, "ul");
    assert_eq!(rect(&ui, "inner").y + rect(&ui, "inner").height, ul.y + ul.height);
    // menu is a list like ul
    assert_eq!(rect(&ui, "mi").x, 40.0);
    assert_eq!(rect(&ui, "menu").y, ul.y + ul.height + 16.0);
}

/// The text styles of the rendering section: italic, bold, mono,
/// underline, line-through, the mark's colors, sub and sup.
#[test]
fn text_level_styles_match_the_rendering_section() {
    let ui = load(
        "<link rel=\"preset\" href=\"html\">
<body>
  <address id=\"address\">a</address>
  <p id=\"p\">x<sup id=\"sup\">2</sup>x<sub id=\"sub\">2</sub> <mark id=\"mark\">m</mark> <cite id=\"cite\">c</cite> <dfn id=\"dfn\">d</dfn>
  <var id=\"var\">v</var> <i id=\"i\">i</i> <em id=\"em\">e</em> <code id=\"code\">c</code> <kbd id=\"kbd\">k</kbd> <samp id=\"samp\">s</samp>
  <u id=\"u\">u</u> <ins id=\"ins\">i</ins> <s id=\"s\">s</s> <del id=\"del\">d</del> <small id=\"small\">s</small> <q id=\"q\">q</q></p>
</body>",
        400.0,
    );
    for name in ["address", "cite", "dfn", "var", "i", "em"] {
        assert_eq!(computed(&ui, name, "font-style"), Value::from("italic"), "{name}");
    }
    for name in ["code", "kbd", "samp"] {
        assert_eq!(computed(&ui, name, "font-family"), Value::from("mono"), "{name}");
    }
    for (name, line) in [("u", "underline"), ("ins", "underline"), ("s", "line-through"), ("del", "line-through")] {
        let v = computed(&ui, name, "text-decoration-line");
        assert!(v.as_str().is_some_and(|v| v.contains(line)), "{name}: {v:?}");
    }
    let mark = ui.layout(id(&ui, "mark")).unwrap();
    assert_eq!((mark.style.paint.background, mark.style.text.color), (0xFFFF_FF00, 0xFF00_0000));
    // small, sub and sup are smaller than the text around them
    let size = |name: &str| ui.layout(id(&ui, name)).unwrap().style.text.font_size;
    let p = size("p");
    for name in ["small", "sub", "sup"] {
        assert!((size(name) - p * 0.83).abs() < 0.01, "{name}: {}", size(name));
    }
    // sup sits above the baseline, sub below it
    let tl = ui.layout(id(&ui, "p")).unwrap().text.clone().unwrap();
    let (base, raised, lowered) = (tl.glyphs[0].y, tl.glyphs[1].y, tl.glyphs[3].y);
    assert!(raised < base && lowered > base, "{base} {raised} {lowered}");
    // q has quotation marks before and after
    let q = id(&ui, "q");
    let generated: Vec<String> = ui.context().node(q).unwrap().children.iter().filter(|&&c| ui.is_generated(c)).map(|&c| ui.get(c, "text").unwrap().as_str().unwrap_or("").to_string()).collect();
    assert_eq!(generated, ["\u{201C}", "\u{201D}"]);
}

/// wbr is a place where a long word may break.
#[test]
fn wbr_lets_a_long_word_break() {
    let ui = load(
        "<link rel=\"preset\" href=\"html\">
<body style=\"margin: 0\">
  <p id=\"with\" style=\"width: 60px\">aaaaaaaa<wbr>bbbbbbbb</p>
  <p id=\"without\" style=\"width: 60px\">aaaaaaaabbbbbbbb</p>
</body>",
        400.0,
    );
    let lines = |name: &str| ui.layout(id(&ui, name)).unwrap().text.as_ref().unwrap().lines.len();
    assert_eq!(lines("with"), 2);
    assert_eq!(lines("without"), 1, "no break without it (overflow-wrap: normal)");
}

/// Gap 617: a form control has its own font (Chromium's `font:
/// -webkit-small-control`), not its parent's, and `display: inline` of a
/// button, input, select or textarea computes to `inline-block`.
#[test]
fn form_controls_have_their_own_font_and_never_display_inline() {
    let ui = load(
        "<link rel=\"preset\" href=\"html\">
<body>
  <div style=\"font-size: 20px; line-height: 1.6; font-weight: bold; font-style: italic; letter-spacing: 2px; text-transform: uppercase\">
    <button id=\"button\" style=\"display: inline\">Go</button><input id=\"input\" style=\"display: inline\" value=\"Go\"><textarea id=\"textarea\" style=\"display: inline\">Go</textarea>
  </div>
</body>",
        400.0,
    );
    for name in ["button", "input", "textarea"] {
        assert_eq!(computed(&ui, name, "line-height"), Value::Float(-1.0), "{name}");
        assert_eq!(computed(&ui, name, "font-weight"), Value::from("normal"), "{name}");
        assert_eq!(computed(&ui, name, "font-style"), Value::from("normal"), "{name}");
        assert_eq!(computed(&ui, name, "text-transform"), Value::from("none"), "{name}");
        assert_eq!(computed(&ui, name, "display"), Value::from("inline-block"), "{name}");
        let l = ui.layout(id(&ui, name)).unwrap();
        assert!((l.style.text.font_size - 13.3333).abs() < 0.001, "{name}: {}", l.style.text.font_size);
    }
    assert_eq!(computed(&ui, "textarea", "font-family"), Value::from("mono"));
}
