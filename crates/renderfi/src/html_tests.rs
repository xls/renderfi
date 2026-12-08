//! The HTML preset: a page written as HTML loads and lays out like one.

use crate::*;
use rf_layout as L;

const PAGE: &str = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html lang="en">
<head><meta charset="utf-8"><title>Demo</title></head>
<body>
  <style>
    .card { padding: 10px; border-width: 1px }
    .row { display: flex; gap: 8px }
  </style>
  <h1 id="title">Hello</h1>
  <p id="intro">Some <b>bold <i>and italic</i></b> text with <a id="link" href="https://example.com">a link</a>.</p>
  <div id="mixed" class="card">loose text <span class="x">in a span</span><div id="inner">a block</div>tail</div>
  <ul id="list"><li id="one">One</li><li id="two">Two</li></ul>
  <ol id="steps"><li id="s1">First</li><li id="s2">Second</li></ol>
  <table id="table">
    <thead><tr><th>Name</th><th>Size</th><th>Kind</th></tr></thead>
    <tbody>
      <tr id="r1"><td id="c1">a</td><td id="c2">1</td><td id="c3">x</td></tr>
      <tr id="r2"><td id="wide" colspan="2">wide</td><td id="c4">y</td></tr>
    </tbody>
  </table>
  <form id="form" class="row">
    <label for="name">Name</label>
    <input id="name" type="text" value="Ada">
    <input id="secret" type="password">
    <button id="send" on-click="send">Send</button>
  </form>
  <img id="pic" src="pic" alt="A picture" width="40" height="30">
  <p id="lines">one<br>two</p>
  <hr>
</body>
</html>"#;

fn load(src: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    (ui, root)
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn type_name(ui: &Ui, node: NodeId) -> String {
    let n = ui.context().node(node).unwrap();
    ui.context().atom_name(ui.context().registry().get(n.ty).unwrap().name).unwrap().to_string()
}

fn kids(ui: &Ui, node: NodeId) -> Vec<String> {
    ui.context().node(node).unwrap().children.iter().map(|&c| type_name(ui, c)).collect()
}

/// `display: table` on a table element keeps the preset's grid: its cells
/// stay side by side. On any other element it is a box as wide as its
/// content (gap 618).
#[test]
fn display_table_keeps_a_table_a_grid() {
    let (ui, _) = load(
        r#"<!DOCTYPE html><link rel="preset" href="html"><body style="margin: 0">
        <table id="t" style="display: table"><tr><td id="a">a</td><td id="b">b</td></tr></table>
        <table id="i" style="display: inline-table"><tr><td id="c">c</td><td id="d">d</td></tr></table>
        <div id="box" style="display: table; margin: 0 auto"><div style="width: 50px; height: 10px"></div></div>
        </body>"#,
    );
    assert_eq!(ui.layout(ui.find("t").unwrap()).unwrap().style.layout.display, L::Display::Grid);
    let (a, b) = (rect(&ui, "a"), rect(&ui, "b"));
    assert_eq!(a.1, b.1, "the cells are in one row");
    assert!(b.0 > a.0);
    let (c, d) = (rect(&ui, "c"), rect(&ui, "d"));
    assert_eq!(c.1, d.1, "the cells are in one row");
    assert_eq!(rect(&ui, "box"), (275.0, rect(&ui, "box").1, 50.0, 10.0), "as wide as its content, centered");
}

#[test]
fn a_page_of_html_lays_out_like_html() {
    let (mut ui, _) = load(PAGE);
    let mut w = ui.take_warnings();
    w.retain(|w| !w.contains("no image named"));
    assert!(w.is_empty(), "{w:?}");
    let id = |name: &str| ui.find(name).unwrap();
    let style = |name: &str| ui.layout(id(name)).unwrap().style.clone();
    // blocks stack and fill the width (the body has a margin of 8)
    let (title, intro) = (rect(&ui, "title"), rect(&ui, "intro"));
    assert_eq!((title.0, title.2), (8.0, 584.0));
    assert!(intro.1 >= title.1 + title.3, "the paragraph is below the heading");
    // heading sizes and margins come from the preset's sheet
    let h1 = style("title");
    assert_eq!((h1.text.font_size, h1.text.bold()), (32.0, true), "2em of the browser's 16 px");
    assert_eq!(style("intro").layout.margin.top, L::Dimension::Px(16.0));
    // inline elements are pieces of the paragraph's text; spans nest like the elements
    assert_eq!(kids(&ui, id("intro")), ["anonymous-span", "b", "anonymous-span", "a", "anonymous-span"]);
    let b = ui.context().node(id("intro")).unwrap().children[1];
    assert_eq!(kids(&ui, b), ["anonymous-span", "i"]);
    let nested = ui.context().node(b).unwrap().children[1];
    let s = ui.layout(nested).unwrap().style.text;
    assert!(s.bold() && s.italic, "the inner span inherits the look of the outer one");
    assert_eq!(ui.layout(id("intro")).unwrap().text.as_ref().unwrap().lines.len(), 1);
    // the link is a piece of the line: it has the box of the paragraph
    let link = rect(&ui, "link");
    assert!(link.2 > 10.0 && link.1 >= intro.1 && link.1 + link.3 <= intro.1 + intro.3 + 1.0, "{link:?} in {intro:?}");
    assert_eq!(ui.get(id("link"), "href").unwrap(), Value::from("https://example.com"));
    // text and inline elements in a block become text nodes around the inner block
    assert_eq!(kids(&ui, id("mixed")), ["anonymous-text", "div", "anonymous-text"]);
    let inner = rect(&ui, "inner");
    assert_eq!(inner.2, rect(&ui, "mixed").2 - 22.0, "a block fills the content box");
    // list items have markers
    assert_eq!(kids(&ui, id("one")), ["li-marker", "anonymous-text"]);
    let marker = |li: &str| ui.get(ui.context().node(id(li)).unwrap().children[0], "text").unwrap();
    assert_eq!((marker("one"), marker("s1"), marker("s2")), (Value::from("\u{2022} "), Value::from("1. "), Value::from("2. ")));
    assert_eq!(rect(&ui, "one").0, 48.0, "list items are indented by 40");
    // a table row is a grid: cells side by side, a colspan takes two columns
    let (c1, c2, c3) = (rect(&ui, "c1"), rect(&ui, "c2"), rect(&ui, "c3"));
    assert!(c1.1 == c2.1 && c2.1 == c3.1 && c1.0 < c2.0 && c2.0 < c3.0);
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(near(c1.2, c3.2) && near(c2.2, c3.2), "equal columns");
    let (wide, c4) = (rect(&ui, "wide"), rect(&ui, "c4"));
    assert!(near(wide.0, c1.0) && near(wide.2, c1.2 + c2.2) && near(c4.0, c3.0), "{wide:?} {c4:?}");
    assert!(rect(&ui, "r2").1 > rect(&ui, "r1").1);
    // a flex form: its fields are items of the row
    let (name, send) = (rect(&ui, "name"), rect(&ui, "send"));
    assert!(name.1 == send.1 || (name.1 - send.1).abs() < 12.0);
    assert!(send.0 > name.0);
    assert_eq!(ui.get(id("name"), "text").unwrap(), Value::from("Ada"));
    assert_eq!(ui.get(id("secret"), "password").unwrap(), Value::Bool(true));
    assert_eq!(type_name(&ui, id("pic")), "img");
    assert_eq!(rect(&ui, "pic").2, 40.0);
    assert_eq!(ui.layout(id("lines")).unwrap().text.as_ref().unwrap().lines.len(), 2, "<br> breaks the line");
}

#[test]
fn clicking_a_link_sends_an_action() {
    let (mut ui, _) = load(PAGE);
    let link = ui.find("link").unwrap();
    // (a point on its letters: the link is a piece of the paragraph's text)
    let (x, y) = crate::html_elements_tests::piece_point(&ui, link, 0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    let actions = ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    assert!(actions.iter().any(|a| &*a.name == "link" && a.target == link), "{actions:?}");
}

#[test]
fn without_the_preset_nothing_changes() {
    let mut ui = Ui::with_threads(1);
    let e = ui.load_markup("<div><p>Hello</p></div>").unwrap_err();
    assert!(e[0].message.contains("unknown element <div>"), "{e:?}");
    assert!(!ui.html_preset());
    assert!(ui.context().registry().find(ui.context().intern("div")).is_none());
    assert!(ui.stylesheet_names().next().is_none());
    // HTML's void elements are an error without it
    assert!(ui.load_markup("<box><input></box>").is_err());
    // from code
    ui.use_html_preset();
    let root = ui.load_markup("<div><p>Hello</p><input></div>").unwrap();
    // (the field sits in a line, as an inline box)
    assert_eq!(kids(&ui, root), ["p", "anonymous-text"]);
}

#[test]
fn list_markers_follow_the_list() {
    let (mut ui, _) = load(PAGE);
    let (steps, list) = (ui.find("steps").unwrap(), ui.find("list").unwrap());
    let marker = |ui: &Ui, li: NodeId| ui.context().node(li).unwrap().children.first().map(|&m| (type_name(ui, m), ui.get(m, "text").unwrap()));
    // a new first item: the numbers move on
    let first = ui.add(None, "li", "").unwrap();
    ui.insert_child(steps, 0, first).unwrap();
    ui.update(600.0, 900.0);
    assert_eq!(marker(&ui, first), Some(("li-marker".to_string(), Value::from("1. "))));
    assert_eq!(marker(&ui, ui.find("s2").unwrap()).unwrap().1, Value::from("3. "));
    // the type from a sheet, from the list, and none
    ui.set_stylesheet("app", "#list { list-style-type: square } #two { list-style: none }").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!(marker(&ui, ui.find("one").unwrap()).unwrap().1, Value::from("\u{25AA} "));
    assert_eq!(kids(&ui, ui.find("two").unwrap()), ["anonymous-text"], "no marker");
    ui.set_style(list, "list-style-type: decimal").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!(marker(&ui, ui.find("one").unwrap()).unwrap().1, Value::from("1. "));
}

/// One change to a UI and the window size.
type Step = Box<dyn Fn(&mut Ui, &mut (f32, f32))>;

/// The same changes in a UI that updates step by step and in one that
/// starts over before every update: boxes, text and pictures are equal.
#[test]
fn incremental_updates_of_a_page_match_full_ones() {
    let (mut inc, _) = load(PAGE);
    let (mut full, _) = load(PAGE);
    let mut size = (600.0, 900.0);
    let steps: Vec<Step> = vec![
        Box::new(|ui, _| {
            let li = ui.add(None, "li", "").unwrap();
            let t = ui.add(Some(li), "text", "").unwrap();
            ui.set(t, "text", "A new item that is long enough to wrap in a narrow window, at least once or twice").unwrap();
            let list = ui.find("steps").unwrap();
            ui.insert_child(list, 1, li).unwrap();
        }),
        Box::new(|_, size| *size = (300.0, 900.0)),
        Box::new(|ui, _| drop(ui.toggle_class(ui.find("mixed").unwrap(), "row"))),
        Box::new(|ui, _| ui.destroy(ui.find("s1").unwrap()).unwrap()),
        Box::new(|ui, _| {
            let row = ui.add(None, "tr", "").unwrap();
            for word in ["p", "q", "r"] {
                let cell = ui.add(Some(row), "td", "").unwrap();
                let t = ui.add(Some(cell), "text", "").unwrap();
                ui.set(t, "text", word).unwrap();
            }
            let body = ui.context().node(ui.find("r1").unwrap()).unwrap().parent.unwrap();
            ui.insert_child(body, 0, row).unwrap();
        }),
        Box::new(|ui, _| ui.destroy(ui.find("r2").unwrap()).unwrap()),
        Box::new(|ui, _| ui.set(ui.find("wide").unwrap_or(ui.find("c1").unwrap()), "colspan", "3").unwrap()),
        Box::new(|ui, _| ui.set_style(ui.find("list").unwrap(), "list-style-type: decimal").unwrap()),
        Box::new(|ui, _| ui.set(ui.context().node(ui.find("title").unwrap()).map(|_| ui.find("title").unwrap()).unwrap(), "text", "A longer heading that wraps").unwrap()),
        Box::new(|_, size| *size = (700.0, 500.0)),
    ];
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc, &mut size);
        step(&mut full, &mut size);
        inc.update(size.0, size.1);
        full.frame.invalidate();
        full.update(size.0, size.1);
        for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
            let (a, b) = (inc.layout(n), full.layout(n));
            assert_eq!(a.is_some(), b.is_some(), "step {k}: {n:?} has a layout");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.style, b.style, "step {k}: style of {n:?}");
                assert_eq!(a.rect, b.rect, "step {k}: rect of {n:?} ({})", type_name(&inc, n));
            }
        }
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}: dump");
        assert!(inc.display_list().flatten() == full.display_list().flatten(), "step {k}: display lists differ");
    }
}

#[test]
fn a_cell_can_span_rows_and_many_columns() {
    let (mut ui, _) = load(r#"<link rel="preset" href="html">
<table id="t">
  <caption id="cap">Plan</caption>
  <tbody>
    <tr id="r1"><td id="tall" rowspan="2">tall</td><td id="a">a</td><td id="b">b</td></tr>
    <tr id="r2"><td id="c">c</td><td id="d">d</td></tr>
    <tr id="r3"><td id="all" colspan="12">all</td></tr>
  </tbody>
</table>"#);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    let (tall, a, b, c, d) = (rect(&ui, "tall"), rect(&ui, "a"), rect(&ui, "b"), rect(&ui, "c"), rect(&ui, "d"));
    let near = |x: f32, y: f32| (x - y).abs() < 0.01;
    // the second row starts in the second column: the first is taken
    assert!(near(c.0, a.0) && near(d.0, b.0) && c.1 > a.1, "{c:?} {a:?}");
    assert!(near(tall.1, a.1) && near(tall.1 + tall.3, c.1 + c.3), "the tall cell is as tall as two rows: {tall:?}");
    // a row is the box around its cells; the caption spans the table
    let (r1, cap, all) = (rect(&ui, "r1"), rect(&ui, "cap"), rect(&ui, "all"));
    assert!(near(r1.0, tall.0) && near(r1.1, tall.1) && r1.2 > 0.0);
    assert!(cap.1 < r1.1 && near(cap.2, rect(&ui, "t").2) && near(cap.2, all.2), "{cap:?} {all:?}");
    // a new colspan from code moves the cells after it
    let a_node = ui.find("a").unwrap();
    ui.set(a_node, "colspan", "2").unwrap();
    ui.update(600.0, 900.0);
    assert!(rect(&ui, "b").0 > b.0 + 1.0, "{:?} {b:?}", rect(&ui, "b"));
}

#[test]
fn the_page_looks_like_a_browser_page_until_the_app_says_otherwise() {
    let (mut ui, root) = load(r#"<link rel="preset" href="html"><div><p id="p">Text</p><a id="a" href="x">link</a></div>"#);
    let style = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.clone();
    let p = ui.find("p").unwrap();
    assert_eq!(style(&ui, p).text.font_size, 16.0);
    assert_eq!(style(&ui, p).text.color, 0xFF00_0000, "black text");
    assert_eq!(style(&ui, root).paint.background, 0xFFFF_FFFF, "on white");
    assert_eq!(style(&ui, ui.find("a").unwrap()).text.color, 0xFF00_00EE);
    // any rule of the app wins
    ui.set_stylesheet("app", "div { font-size: 13px; color: #ccc; background-color: #222 }").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!(style(&ui, p).text.font_size, 13.0);
    assert_eq!(style(&ui, p).text.color, 0xFFCC_CCCC);
}

#[test]
fn the_background_of_body_paints_the_whole_page() {
    let (mut ui, root) = load(r#"<link rel="preset" href="html"><html><body id="b" style="background-color: #f6f7f9"><div style="margin: 32px; height: 100px">x</div></body></html>"#);
    let bg = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.paint.background;
    let body = ui.find("b").unwrap();
    // the root fills the window and has the color; the body paints none of its own
    assert_eq!(bg(&ui, root), 0xFFF6_F7F9);
    assert_eq!(bg(&ui, body), 0);
    // a color on the root element wins, and the body paints its own box
    ui.set_stylesheet("app", "html { background-color: #112233 }").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!((bg(&ui, root), bg(&ui, body)), (0xFF11_2233, 0xFFF6_F7F9));
    // no color on either: white, like a browser
    let (ui, root) = load(r#"<link rel="preset" href="html"><html><body><p>x</p></body></html>"#);
    assert_eq!(ui.layout(root).unwrap().style.paint.background, 0xFFFF_FFFF);
    // a new color of the body from code reaches the root
    let (mut ui, root) = load(r#"<link rel="preset" href="html"><html><body id="b"><p>x</p></body></html>"#);
    let body = ui.find("b").unwrap();
    ui.set(body, "background-color", "#ff0000").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!((bg(&ui, root), bg(&ui, body)), (0xFFFF_0000, 0));
}

#[test]
fn form_widgets_need_rf_widgets() {
    // (the page loads: a warning says which widget the control needs)
    let mut ui = Ui::with_threads(1);
    let cases = [
        (r#"<input type="checkbox">"#, "'checkbox' widget", "a text field"),
        (r#"<input type="radio" name="x">"#, "'radio' widget", "a text field"),
        (r#"<input type="range">"#, "'slider' widget", "a text field"),
        ("<select><option>a</option></select>", "'select' widget", "an inline element"),
    ];
    for (src, what, now) in cases {
        ui.load_markup(&format!(r#"<link rel="preset" href="html"><div>{src}</div>"#)).unwrap();
        let w = ui.take_warnings();
        assert!(w.iter().any(|w| w.contains(what) && w.contains("Widgets::install") && w.contains(now)), "{src}: {w:?}");
    }
}

/// `details:open`, `details::details-content` (the children but the
/// first summary) and `::file-selector-button` (the file input) in the
/// HTML preset.
#[test]
fn details_content_open_and_the_file_button() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    ui.set_stylesheet("app", "*, *::before, *::after { box-sizing: border-box } details::details-content { color: #ff0000 } details:open > summary { color: #0000ff } input::file-selector-button { color: #00ff00 } dialog:open { width: 77px }").unwrap();
    let root = ui.load_markup(r#"<div><details id="d" open><summary id="s">Title</summary><p id="p">Body</p></details><input id="f" type="file"><dialog id="g" open><p>x</p></dialog></div>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let color = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.text.color;
    assert_eq!(color(&ui, "p"), 0xFFFF_0000);
    assert_eq!(color(&ui, "s"), 0xFF00_00FF);
    assert_eq!(color(&ui, "f"), 0xFF00_FF00);
    assert_eq!(ui.layout(ui.find("g").unwrap()).unwrap().rect.width, 77.0);
    // closed: not :open; its content is hidden
    ui.set(ui.find("d").unwrap(), "open", false).unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(color(&ui, "s"), 0xFF00_00FF);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

/// As in browsers: a field does not take `text-align` from a centered
/// column (the user-agent sheet gives input, textarea and select
/// `text-align: start`), and the app's CSS can still set it.
#[test]
fn fields_start_their_text_in_a_centered_column() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<body style="text-align: center">
  <style>.mid { text-align: center }</style>
  <div style="display: flex"><input id="a" value="player_4821"></div>
  <input id="b" placeholder="Code"><textarea id="t">x</textarea>
  <input id="c" class="mid" value="x"><p id="p">text</p>
</body>"#);
    let align = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.text.align;
    assert_eq!(align("a"), rf_core::style::TextAlign::Start);
    assert_eq!(align("b"), rf_core::style::TextAlign::Start);
    assert_eq!(align("t"), rf_core::style::TextAlign::Start);
    assert_eq!(align("c"), rf_core::style::TextAlign::Center, "the app's CSS wins");
    assert_eq!(align("p"), rf_core::style::TextAlign::Center, "other text still inherits");
}

/// As in browsers: a button centers its content only while its display is
/// its own. `display: flex` from the app makes it a plain flex container
/// (justify-content: normal), so a switch's knob sits at the start.
#[test]
fn a_flex_button_does_not_center_its_content() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<body>
  <button id="switch" style="display:flex; align-items:center; width:44px; height:26px; padding:2px; border:1.5px solid"><div id="knob" style="width:19px;height:19px"></div></button>
  <button id="plain" style="width:44px; height:26px; padding:2px; border:1.5px solid"><div id="dot" style="width:19px;height:19px"></div></button>
  <button id="grid" style="display:grid; width:44px; height:26px; padding:2px; border:1.5px solid"><span id="cell" style="width:19px;height:19px"></span></button>
</body>"#);
    let rel = |outer: &str, inner: &str| {
        let (o, i) = (rect(&ui, outer), rect(&ui, inner));
        (i.0 - o.0, i.1 - o.1)
    };
    // Chromium at device pixel ratio 1: the knob at x = 3 (the border of
    // 1.5px is drawn and laid out as 1px, + padding 2), centered in height
    // (the height is snapped to whole pixels)
    assert_eq!(rel("switch", "knob").0, 3.0);
    assert!((rel("switch", "knob").1 - 3.5).abs() <= 0.5);
    // the button's own display: the content in the middle
    assert_eq!(rel("plain", "dot").0, 12.5);
    assert!((rel("plain", "dot").1 - 3.5).abs() <= 0.5);
    // a grid: at the start
    assert_eq!(rel("grid", "cell").0, 3.0);
}

/// Without the widgets, the preset gives the text fields a browser's look:
/// a white field, a 1px gray border, 1px 2px of padding, a 13.333px font.
/// The app's CSS still wins.
#[test]
fn fields_have_a_browser_look_without_the_widgets() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<body>
  <input id="a" value="x"><textarea id="t">y</textarea>
  <input id="flat" style="border: none; padding: 0; background: transparent" value="z">
</body>"#);
    let l = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().clone();
    let a = l("a");
    assert_eq!(a.style.paint.background, 0xFFFF_FFFF);
    assert_eq!((a.content.x - a.rect.x, a.content.y - a.rect.y), (3.0, 2.0), "border 1 and padding 1px 2px");
    assert_eq!(a.style.text.font_size, 13.333);
    let t = l("t");
    assert_eq!(t.content.x - t.rect.x, 3.0);
    let flat = l("flat");
    assert_eq!(flat.content.x - flat.rect.x, 0.0);
    assert_eq!(flat.style.paint.background >> 24, 0);
}

/// Found by a port of a web app: a logo with `width: 100%` in a link with
/// `flex: 0 1 40%`. The svg adds nothing to the link's min-content width
/// (CSS Sizing 3, compressible replaced elements), so the link keeps its 40 %.
#[test]
fn a_percent_wide_svg_does_not_widen_its_flex_item() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<header id="h" style="display: flex; justify-content: space-between; width: 380px">
  <a id="a" style="display: block; flex: 0 1 40%"><svg id="logo" viewBox="0 0 319 52" style="width: 100%"><rect width="319" height="52"/></svg></a>
  <p id="p" style="margin: 0">text</p>
</header>"#);
    let (_, _, aw, _) = rect(&ui, "a");
    let (_, _, w, h) = rect(&ui, "logo");
    assert_eq!(aw, 152.0);
    assert!((w - 152.0).abs() < 0.01 && (h - 24.777).abs() < 0.01, "{w} x {h}");
}

/// `line-height: normal` (the preset's, as in browsers): the font's ascent,
/// descent and line gap, each rounded to whole pixels. The built-in sans
/// font (Noto Sans) has 1.069 and 0.293 em and no gap: at 16 px 17.1 + 4.69
/// is 17 + 5, at 13 px 13.9 + 3.81 is 14 + 4.
#[test]
fn line_height_normal_comes_from_the_font() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<div><p id="a" style="margin: 0">one<br>two</p><p id="b" style="margin: 0; font-size: 13px">one<br>two</p><p id="c" style="margin: 0; font: 13px sans-serif">x</p></div>"#);
    let lines = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().text.as_ref().unwrap().lines.iter().map(|l| (l.top, l.height, l.baseline)).collect::<Vec<_>>();
    assert_eq!(lines("a"), [(0.0, 22.0, 17.0), (22.0, 22.0, 39.0)]);
    assert_eq!(lines("b"), [(0.0, 18.0, 14.0), (18.0, 18.0, 32.0)]);
    assert_eq!(rect(&ui, "a").3, 44.0);
    // the `font` shorthand sets `line-height: normal` too
    assert_eq!(rect(&ui, "c").3, 18.0);
}

/// The text of each line of a text node.
fn line_texts(ui: &Ui, id: &str) -> Vec<String> {
    let n = ui.find(id).unwrap();
    let text = match ui.get(n, "text") {
        Ok(Value::String(s)) => s.to_string(),
        v => panic!("#{id}: {v:?}"),
    };
    ui.layout(n).unwrap().text.as_ref().unwrap().lines.iter().map(|l| text[l.start..l.end].trim().to_string()).collect()
}

/// `overflow-wrap: normal` (the default, as on the web): a line breaks
/// only between words. A word wider than the box sticks out; `break-word`
/// and `anywhere` cut it, and `anywhere` also lets the box shrink.
#[test]
fn a_word_wider_than_its_box_stays_whole() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<div style="font-size: 36px; line-height: 1">
  <p id="n" style="margin: 0; max-width: 120px">Welcome back</p>
  <p id="bw" style="margin: 0; max-width: 120px; overflow-wrap: break-word">Welcome back</p>
  <div style="display: flex; width: 300px"><p id="any" style="margin: 0; overflow-wrap: anywhere">Welcome</p><p id="word" style="margin: 0; overflow-wrap: break-word">Welcome</p><div style="width: 2000px; flex-shrink: 0"></div></div>
</div>"#);
    assert_eq!(line_texts(&ui, "n"), ["Welcome", "back"]);
    assert_eq!(rect(&ui, "n").3, 72.0);
    let cut = line_texts(&ui, "bw");
    assert!(cut.len() == 3 && cut[0].len() < 7, "{cut:?}");
    // in a row with no room: `anywhere` shrinks to a letter, `break-word` keeps the word's width
    let (any, word) = (rect(&ui, "any").2, rect(&ui, "word").2);
    assert!(any < 40.0 && word > 100.0, "{any} {word}");
}

/// `text-wrap: balance` and `pretty` choose only among the breaks between
/// words: they never cut a word, also when a word is wider than the box.
#[test]
fn balance_and_pretty_break_only_between_words() {
    let (ui, _) = load(r#"<link rel="preset" href="html">
<div style="font-size: 36px; line-height: 1; text-transform: uppercase">
  <h1 id="b" style="font-size: 36px; max-width: 273px; text-wrap: balance; text-align: center">Welcome back</h1>
  <h1 id="k" style="font-size: 36px; max-width: 273px; text-wrap: balance; word-break: keep-all">Welcome back</h1>
  <h1 id="w" style="font-size: 36px; max-width: 120px; text-wrap: balance">Welcome back</h1>
  <h1 id="p" style="font-size: 36px; max-width: 120px; text-wrap: pretty">Welcome back</h1>
</div>"#);
    for id in ["b", "k", "w", "p"] {
        assert_eq!(line_texts(&ui, id), ["Welcome", "back"], "#{id}");
    }
}

/// Balanced (and pretty) lines are broken at a narrower width, but they
/// are aligned in the box's own width: in Chromium each line of these is
/// centered in its box. The port's probe: a 300 px flex column; 1: a box
/// with `max-width: 200px` and auto margins, 2: stretched, 3:
/// `align-self: center` (as wide as the column: its text wraps there).
#[test]
fn balanced_lines_are_centered_in_their_box() {
    let (mut ui, _) = load(r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px">
  <style>
    .col { width: 300px; display: flex; flex-direction: column; margin-bottom: 10px }
    h1, p { font: 700 24px/1 sans-serif; text-align: center; margin: 0 0 6px }
    .a { margin-left: auto; margin-right: auto; max-width: 200px; text-wrap: balance }
    .b { text-wrap: balance }
    .c { align-self: center }
  </style>
  <div class="col">
    <h1 id="a" class="a">Welcome back to it</h1>
    <h1 id="b" class="b">Welcome back</h1>
    <p id="c" class="c" style="text-wrap: balance">Welcome back to the place where it wraps</p>
    <p id="d" class="c" style="text-wrap: pretty">Welcome back to the place where it wraps</p>
  </div>
</body>"#);
    let check = |ui: &Ui, id: &str, width: f32| {
        let l = ui.layout(ui.find(id).unwrap()).unwrap();
        assert_eq!(l.rect.width, width, "#{id}");
        let text = l.text.as_ref().unwrap();
        assert!(text.lines.len() >= 2, "#{id}: {:?}", text.lines);
        for line in &text.lines {
            assert!((line.x - (width - line.width) / 2.0).abs() < 0.5, "#{id}: a line at {} of {} in {width}", line.x, line.width);
        }
    };
    check(&ui, "a", 200.0);
    check(&ui, "c", 300.0);
    check(&ui, "d", 300.0);
    assert_eq!(ui.layout(ui.find("b").unwrap()).unwrap().rect.width, 300.0);
    // the same after a change that lays the column out again
    let b = ui.find("b").unwrap();
    ui.set(b, "text", Value::from("Welcome back again")).unwrap();
    ui.update(600.0, 900.0);
    check(&ui, "a", 200.0);
    check(&ui, "c", 300.0);
}

/// A QOI picture of `w` x `h` pixels of one color.
fn qoi(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"qoif".to_vec();
    b.extend(w.to_be_bytes());
    b.extend(h.to_be_bytes());
    b.extend([4, 0, 0xff, 200, 120, 40, 255]);
    let mut left = (w * h - 1) as usize;
    while left > 0 {
        let run = left.min(62);
        b.push(0xc0 | (run as u8 - 1));
        left -= run;
    }
    b.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    b
}

/// Found by a port of a web app (every card with a picture): a picture
/// that is `position: absolute` with `inset: 0; width: 100%; height: 100%`
/// fills its card. It adds nothing to the size of the card (it is out of
/// the flow), and with `z-index: -1` in an `isolation: isolate` box it is
/// drawn above the card's background and under its words. Chromium: every
/// card is 120 x 150, the picture too.
#[test]
fn an_absolute_picture_fills_its_card() {
    let mut ui = Ui::with_threads(1);
    ui.load_image("hero", &qoi(960, 640)).unwrap();
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html">
<body style="background: #222; color: white; margin: 0; padding: 10px">
  <style>
    .row { display: flex; gap: 8px; width: 380px; overflow-x: auto; }
    .card { position: relative; flex: 0 0 120px; display: flex; height: 150px; }
    .face { position: relative; flex: 1; min-width: 0; display: flex; flex-direction: column; justify-content: flex-end; border-radius: 16px; overflow: hidden; background: #0008a8; }
    .host { position: absolute; inset: 0; isolation: isolate; }
    .host img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; z-index: -1; object-position: center top; }
    .words { position: relative; z-index: 2; padding: 0 8px 8px; text-align: center; }
  </style>
  <div class="row">
    <div id="c1" class="card"><div id="f1" class="face"><span id="host" class="host"><img id="img" alt="" src="hero"></span><div id="w1" class="words">one</div></div></div>
    <div id="c2" class="card"><div class="face"><div class="words">two</div></div></div>
    <div id="c3" class="card"><div class="face"><div class="words">three</div></div></div>
  </div>
</body>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 170.0);
    assert_eq!(rect(&ui, "c1"), (10.0, 10.0, 120.0, 150.0), "{}", ui.dump_tree());
    assert_eq!(rect(&ui, "c2"), (138.0, 10.0, 120.0, 150.0));
    assert_eq!(rect(&ui, "c3"), (266.0, 10.0, 120.0, 150.0));
    assert_eq!(rect(&ui, "host"), (10.0, 10.0, 120.0, 150.0), "{}", ui.dump_tree());
    assert_eq!(rect(&ui, "img"), (10.0, 10.0, 120.0, 150.0));
    let words = rect(&ui, "w1");
    assert!(words.0 == 10.0 && words.2 == 120.0 && words.1 > 100.0, "{words:?}");
    // drawn: the picture over the card's background, in its round corners,
    // the words over the picture
    let s = ui.render(400, 170, 1.0);
    assert_eq!((s.pixel(70, 20), s.pixel(190, 20), s.pixel(11, 11)), (0xffc8_7828, 0xff00_08a8, 0xff22_2222));
    let white = (130..152).flat_map(|y| (10..130).map(move |x| (x, y))).filter(|&(x, y)| s.pixel(x, y) == 0xffff_ffff).count();
    assert!(white > 10, "the words show over the picture");
}

/// A child with `height: 100%` in a box whose height comes from
/// `aspect-ratio`: the height is definite (CSS Sizing 4: a size worked
/// out from a definite size through the aspect ratio is definite), also
/// for a button (a flex row that centers its content) and for a flex
/// item in a column whose height is not definite. Chromium: every
/// `.fill` is 160 x 90.
#[test]
fn a_height_from_aspect_ratio_is_a_base_for_percentages() {
    const PAGE: &str = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><head><style>
body { margin: 20px }
.box { display: block; width: 160px; aspect-ratio: 16 / 9; padding: 0; border: 0; margin: 0 0 10px }
.fill { width: 100%; height: 100% }
</style></head>
<body>
  <div class="box" id="a"><div class="fill" id="fa"></div></div>
  <button class="box" id="b"><div class="fill" id="fb"></div></button>
  <button class="box" id="c" style="aspect-ratio: auto; height: 90px"><div class="fill" id="fc"></div></button>
  <div class="box" id="d"><div style="display: contents"><div class="fill" id="fd"></div></div></div>
  <button class="box" id="e"><div style="display: contents"><div class="fill" id="fe"></div></div></button>
  <button class="box" id="f"><div class="fill" id="ff" style="display: flex"></div></button>
  <div style="display: flex; flex-direction: column; width: 160px"><button class="box" id="g" style="width: 100%"><div class="fill" id="fg"></div></button></div>
  <div style="display: flex; flex-direction: column; width: 160px"><div class="box" id="h" style="width: 100%"><div class="fill" id="fh"></div></div></div>
  <div style="display: flex; width: 160px; align-items: flex-start"><button class="box" id="i"><div class="fill" id="fi"></div></button></div>
</body></html>"#;
    let (mut ui, _) = load(PAGE);
    let cases = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    let sizes = |ui: &Ui| -> Vec<(f32, f32, f32, f32)> { cases.iter().map(|c| rect(ui, &format!("f{c}"))).collect() };
    for c in cases {
        let (bx, by, bw, bh) = rect(&ui, c);
        let (x, y, w, h) = rect(&ui, &format!("f{c}"));
        assert_eq!((bw, bh), (160.0, 90.0), "#{c}");
        assert_eq!((x, y, w, h), (bx, by, 160.0, 90.0), "#{c}: the fill covers its box");
    }
    // a new width: the incremental update gives what a full one gives
    let g = ui.find("g").unwrap();
    ui.set_style(g, "width: 50%").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!(rect(&ui, "fg").2, 80.0);
    assert_eq!(rect(&ui, "fg").3, 45.0);
    let inc = sizes(&ui);
    ui.frame.invalidate();
    ui.update(600.0, 900.0);
    assert_eq!(inc, sizes(&ui));
}

/// A new background of `body` goes to the root (the page background). The
/// root's own style is made again for it: no other node is styled a
/// second time. A theme switch styles every node once, not twice.
#[test]
fn a_new_body_background_styles_each_node_once() {
    let rows: String = (0..60).map(|i| format!("<div class=\"row\"><span>row {i}</span></div>")).collect();
    let page = format!(
        r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html id="html"><body>
  <style>
    :root {{ --bg: #ffffff; --ink: #202020 }}
    html.dark {{ --bg: #101010; --ink: #f0f0f0 }}
    body {{ background-color: var(--bg); color: var(--ink) }}
    .row {{ padding: 2px }}
  </style>
  {rows}
</body></html>"#
    );
    let (mut ui, root) = load(&page);
    ui.update(400.0, 300.0);
    let nodes = ui.context().tree().iter().count();
    let html = ui.find("html").unwrap();
    for dark in [true, false, true] {
        ui.set_class(html, "dark", dark).unwrap();
        let styled = ui.update(400.0, 300.0).styled;
        assert!(styled >= 60, "the theme styles the page: {styled}");
        assert!(styled <= nodes + 2, "each node once: {styled} styled of {nodes} nodes");
        let want = if dark { 0xFF10_1010 } else { 0xFFFF_FFFF };
        assert_eq!(ui.layout(root).unwrap().style.paint.background, want, "the root has the background of body");
    }
}

/// The boxes of the box-sizing tests: a div, a button, a text input, a
/// search input, a textarea, a table, an element HTML does not know (made
/// inline-block) and an RFML box, each with width 200, padding 20 and a
/// border of 1; and a `::before` with width 50 and padding 5.
fn box_sizing_page(reset: &str) -> String {
    format!(
        r#"<link rel="preset" href="html">
<body>
  <style>
    {reset}
    .s {{ width: 200px; padding: 20px; border: 1px solid black }}
    x-card {{ display: inline-block }}
    #d::before {{ content: 'a'; display: block; width: 50px; padding: 5px }}
  </style>
  <div id="d" class="s"></div>
  <button id="b" class="s">Go</button>
  <input id="t" class="s">
  <input id="q" class="s" type="search">
  <textarea id="a" class="s"></textarea>
  <table id="tb" class="s"><tr><td>x</td></tr></table>
  <x-card id="x" class="s"></x-card>
  <box id="r" class="s"/>
</body>"#
    )
}

fn width_of(ui: &Ui, id: &str) -> f32 {
    rect(ui, id).2
}

/// The width of the `::before` node of `#d`.
fn before_width(ui: &Ui) -> f32 {
    let d = ui.find("d").unwrap();
    let g = ui.context().node(d).unwrap().children.iter().copied().find(|&c| type_name(ui, c) == "pseudo-before").expect("a ::before");
    ui.layout(g).unwrap().rect.width
}

/// A page of the HTML preset has the browser's box-sizing: a div, a text
/// input, a textarea, an unknown element and `::before` are content boxes
/// (200 + 2 x 20 + 2 x 1 = 242); a button, a search input and a table are
/// border boxes (200), as in Chromium's built-in sheet. RFML's own `box`
/// stays a border box.
#[test]
fn box_sizing_of_a_page_is_the_browsers() {
    let (ui, _) = load(&box_sizing_page(""));
    for (id, want) in [("d", 242.0), ("b", 200.0), ("t", 242.0), ("q", 200.0), ("a", 242.0), ("tb", 200.0), ("x", 242.0), ("r", 200.0)] {
        assert_eq!(width_of(&ui, id), want, "#{id}");
    }
    assert_eq!(before_width(&ui), 60.0, "::before is a content box");
}

/// The usual reset of a web app (`*, *::before, *::after { box-sizing:
/// border-box }`) wins over the preset's sheet: every box is 200 wide.
#[test]
fn a_box_sizing_reset_wins_over_the_preset() {
    let (ui, _) = load(&box_sizing_page("*, *::before, *::after { box-sizing: border-box }"));
    for id in ["d", "b", "t", "q", "a", "tb", "x", "r"] {
        assert_eq!(width_of(&ui, id), 200.0, "#{id}");
    }
    assert_eq!(before_width(&ui), 50.0, "::before follows the reset");
}

/// Without the preset every type is a border box, as before.
#[test]
fn box_sizing_without_the_preset_stays_border_box() {
    let (ui, _) = load(r#"<box><box id="r" style="width: 200; padding: 20; border-width: 1"/><input id="t" style="width: 200; padding: 20; border-width: 1"/><text id="x" style="width: 200; padding: 20; border-width: 1">a</text></box>"#);
    for id in ["r", "t", "x"] {
        assert_eq!(width_of(&ui, id), 200.0, "#{id}");
    }
}

/// A native widget (`register_native`) on a page of the preset keeps its
/// border box.
#[test]
fn a_native_widget_on_a_page_keeps_its_border_box() {
    struct Plain;
    impl crate::NativeWidget for Plain {
        fn paint(&mut self, _cx: &mut crate::WidgetCx, _p: &mut crate::native::Painter) {}
    }
    let mut ui = Ui::with_threads(1);
    ui.register_native("gauge", "box", Vec::new(), &[], |_| Box::new(Plain)).unwrap();
    let root = ui
        .load_markup(r#"<link rel="preset" href="html"><body><div><gauge id="g" style="width: 200px; padding: 20px; border: 1px solid black"/></div></body>"#)
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(width_of(&ui, "g"), 200.0);
}

/// Changes of box-sizing on a page of the preset (a class that sets it,
/// a type that changes, a new div) lay out as a full update does.
#[test]
fn box_sizing_changes_on_a_page_match_full_updates() {
    let page = box_sizing_page(".bb { box-sizing: border-box } .cb { box-sizing: content-box }");
    let (mut inc, _) = load(&page);
    let (mut full, _) = load(&page);
    let steps: Vec<Step> = vec![
        Box::new(|ui, _| drop(ui.toggle_class(ui.find("d").unwrap(), "bb"))),
        Box::new(|ui, _| drop(ui.toggle_class(ui.find("b").unwrap(), "cb"))),
        Box::new(|ui, _| drop(ui.toggle_class(ui.find("d").unwrap(), "bb"))),
        Box::new(|ui, _| ui.set(ui.find("q").unwrap(), "type", "text").unwrap()),
        Box::new(|ui, _| {
            let div = ui.add(None, "div", "width: 100px; padding: 10px").unwrap();
            let body = ui.context().node(ui.find("d").unwrap()).unwrap().parent.unwrap();
            ui.insert_child(body, 0, div).unwrap();
        }),
    ];
    let mut size = (600.0, 900.0);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc, &mut size);
        step(&mut full, &mut size);
        inc.update(size.0, size.1);
        full.frame.invalidate();
        full.update(size.0, size.1);
        for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
            let (a, b) = (inc.layout(n), full.layout(n));
            assert_eq!(a.is_some(), b.is_some(), "step {k}: {n:?} has a layout");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.rect, b.rect, "step {k}: rect of {n:?} ({})", type_name(&inc, n));
            }
        }
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}: dump");
    }
    assert_eq!(width_of(&inc, "q"), 242.0, "a search input that became a text input is a content box");
    assert_eq!(width_of(&inc, "b"), 242.0, "the button with content-box");
}
