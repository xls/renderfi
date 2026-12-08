//! The HTML preset with the widgets of rf-widgets: HTML's controls are
//! widgets, and they work with labels, forms and the rest of the page.

use renderfi::{Key, Value};
use rf_widgets::{check, color, number, progress, select};

mod common;
use common::{Test, WidgetTest};
use rf_testkit::{css, id};

fn ty(t: &Test, n: &str) -> String {
    let ctx = t.ui.context();
    ctx.atom_name(ctx.registry().get(ctx.node(t.by_id(n)).unwrap().ty).unwrap().name).unwrap().to_string()
}

fn kids(t: &Test, n: &str) -> Vec<String> {
    let ctx = t.ui.context();
    ctx.node(t.by_id(n)).unwrap().children.iter().map(|&c| ctx.atom_name(ctx.registry().get(ctx.node(c).unwrap().ty).unwrap().name).unwrap().to_string()).collect()
}

/// A button holds an icon and text: the button widget, its content built
/// like the web's.
#[test]
fn a_button_with_an_icon_and_text() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<div>
  <button id="save" on-click="save"><svg id="icon" viewBox="0 0 24 24" width="16" height="16"><path d="M4 12 L20 12" stroke="black"/></svg> <span id="label">Save</span></button>
</div>"#,
    );
    assert_eq!(ty(&t, "save"), "button");
    assert_eq!(kids(&t, "save"), ["svg", "anonymous-text"]);
    let (icon, label) = (t.rect_of(t.by_id("icon")), t.rect_of(t.ui.context().node(t.by_id("save")).unwrap().children[1]));
    assert!(label.x >= icon.x + icon.width - 0.01, "side by side: {icon:?} {label:?}");
    t.click(id("icon")).expect("save");
    assert_eq!(t.ui.accessible_name(t.by_id("save")), "Save");
}

/// An svg with a width or height in a button keeps that size, as in a
/// browser, alone or beside text; an svg with no size is the widgets'
/// 1em icon; a rule of the page wins over both. (A React port drew 16 x 16
/// for `width="20"` in a 16px button; Chromium: 20 x 20.)
#[test]
fn an_svg_with_a_size_in_a_button_keeps_it() {
    let t = Test::open(
        r#"<link rel="preset" href="html">
<div style="font-size: 16px">
  <style>
    .back { display: flex; align-items: center; justify-content: center; width: 40px; height: 40px }
    .btn { font-size: 14px }
    .small { font-size: 13px }
    .page svg { width: 24px; height: 24px }
  </style>
  <button class="back"><svg id="alone" viewBox="0 0 24 24" width="20" height="20"><path d="M4 12 L20 12" stroke="black"/></svg></button>
  <button class="btn"><svg id="beside" viewBox="0 -960 960 960" width="15" height="15"><path d="M0 0 L960 0" stroke="black"/></svg> Save</button>
  <button class="small"><svg id="small" viewBox="0 0 24 24" width="16" height="16"><path d="M4 12 L20 12" stroke="black"/></svg></button>
  <button class="btn"><svg id="bare" viewBox="0 0 24 24"><path d="M4 12 L20 12" stroke="black"/></svg> Bare</button>
  <button class="btn page"><svg id="ruled" viewBox="0 0 24 24" width="15" height="15"><path d="M4 12 L20 12" stroke="black"/></svg></button>
</div>"#,
    );
    let size = |n: &str| {
        let r = t.rect_of(t.by_id(n));
        (r.width, r.height)
    };
    assert_eq!(size("alone"), (20.0, 20.0));
    assert_eq!(size("beside"), (15.0, 15.0));
    assert_eq!(size("small"), (16.0, 16.0));
    assert_eq!(size("bare"), (14.0, 14.0), "the widgets' icon: 1em");
    assert_eq!(size("ruled"), (24.0, 24.0), "the page's rule wins");
}

/// `title` on any element is its tooltip.
#[test]
fn a_title_is_a_tooltip() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<div><p id="tip" title="More about this">Hover me</p></div>"#,
    );
    let at = t.at("tip");
    t.input(renderfi::Input::PointerMove { x: at.0, y: at.1 });
    t.advance(1.0);
    t.update();
    let tip = t.app.tooltip_node().expect("a tooltip shows");
    assert!(t.ui.shown_text(t.ui.context().node(tip).unwrap().children[0]).contains("More about this"));
}

/// A label around a checkbox, and one for a radio: a click on the label
/// works the control, and names it.
#[test]
fn labels_work_their_widgets() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<form>
  <label id="l-cb"><input id="cb" type="checkbox" name="news"> Send me news</label>
  <div><input id="r1" type="radio" name="size" value="s" checked><label id="l-r2" for="r2">Medium</label><input id="r2" type="radio" name="size" value="m"></div>
</form>"#,
    );
    t.expect(id("cb")).unchecked();
    // the text of the label, not the box
    let text = t.ui.context().node(t.by_id("l-cb")).unwrap().children[1];
    let r = t.rect_of(text);
    t.click((r.x + r.width - 4.0, r.y + r.height / 2.0));
    t.expect(id("cb")).checked();
    // (the label is a piece of the line with the radios: a point on its letters)
    let r1 = t.rect_of(t.by_id("r1"));
    t.click((r1.x + r1.width + 6.0, r1.y + r1.height / 2.0));
    t.expect(id("r2")).checked();
    t.expect(id("r1")).unchecked();
    assert_eq!(t.ui.accessible_name(t.by_id("cb")), "Send me news");
    assert_eq!(t.ui.accessible_name(t.by_id("r2")), "Medium");
}

/// The input types and form elements that are widgets.
#[test]
fn input_types_are_widgets() {
    let mut t = Test::open(
        r##"<link rel="preset" href="html">
<form id="f" on-submit="save">
  <input id="num" name="n" type="number" min="0" max="10" step="0.5" value="2.5">
  <input id="day" name="day" type="date" min="2026-01-01" value="2026-11-28">
  <input id="at" name="at" type="time" value="09:30">
  <input id="col" name="col" type="color" value="#3366cc">
  <input id="city" name="city" list="cities" placeholder="City">
  <datalist id="cities"><option value="Berlin"></option><option value="Paris"></option></datalist>
  <progress id="p" value="30" max="100"></progress>
  <progress id="busy"></progress>
  <meter id="m" min="10" max="20" value="15"></meter>
  <select id="sel" name="plan"><option value="a">A</option><option value="b" selected>B</option></select>
  <input id="cb" type="checkbox" name="agree" checked>
</form>"##,
    );
    assert_eq!(
        [ty(&t, "num"), ty(&t, "day"), ty(&t, "at"), ty(&t, "col"), ty(&t, "city"), ty(&t, "p"), ty(&t, "m")],
        ["number-field", "date-picker", "time-picker", "color-picker", "combo-box", "progress", "progress"]
    );
    assert_eq!(number::value(&t.ui, t.by_id("num")), 2.5);
    assert_eq!(t.ui.get(t.by_id("num"), "step").unwrap(), Value::Float(0.5));
    assert_eq!(t.ui.get(t.by_id("day"), "value").unwrap(), Value::from("2026-11-28"));
    assert_eq!(t.ui.get(t.by_id("at"), "value").unwrap(), Value::from("09:30"));
    assert_eq!(color::to_hex(color::value(&t.ui, t.by_id("col"))), "#3366cc");
    // the datalist's options are the combo-box's suggestions
    assert_eq!(kids(&t, "city").iter().filter(|k| *k == "option").count(), 2);
    // progress: value / max; without a value it runs; a meter from min to max
    assert_eq!(progress::fraction(&t.ui, t.by_id("p")), 0.3);
    assert_eq!(t.ui.get(t.by_id("busy"), "indeterminate").unwrap(), Value::Bool(true));
    assert_eq!(progress::fraction(&t.ui, t.by_id("m")), 0.5);
    assert_eq!(select::value(&t.ui, t.by_id("sel")), "b");
    // the form's data has every named field
    let data = t.ui.form_data(t.by_id("f"));
    let get = |k: &str| data.iter().find(|d| d.0 == k).map(|d| d.1.as_str()).unwrap_or("-").to_string();
    assert_eq!([get("n"), get("day"), get("at"), get("col"), get("plan"), get("agree")], ["2.5", "2026-11-28", "09:30", "#3366cc", "b", "on"]);
    let cb = t.by_id("cb");
    check::set_checked(&mut t.ui, cb, false).unwrap();
    assert!(!t.ui.form_data(t.by_id("f")).iter().any(|d| d.0 == "agree"), "an unchecked box sends nothing");
}

/// `<dialog>` is the dialog widget: open, modal.
#[test]
fn a_dialog_element_is_the_dialog_widget() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<div>
  <dialog id="dlg" open modal title="Hello"><p>Are you sure?</p></dialog>
</div>"#,
    );
    assert_eq!(ty(&t, "dlg"), "dialog");
    t.expect(id("dlg")).visible();
    assert_eq!(t.ui.modal_scope(), Some(t.by_id("dlg")));
    t.key(Key::Escape);
    t.update();
}

/// As a browser's showModal() dialog: a press outside does not close it;
/// with `closedby="any"` it does, and with `closedby="none"` Escape does
/// not.
#[test]
fn a_dialog_closes_by_its_closedby() {
    let page = |by: &str| format!(r#"<link rel="preset" href="html"><div><dialog id="dlg" open modal {by} on-close="closed"><p>Are you sure?</p></dialog></div>"#);
    let mut t = Test::open(&page(""));
    assert!(!t.click(rf_testkit::Target::Point(2.0, 2.0)).has("closed"), "a press outside does not close it");
    let mut t = Test::open(&page(r#"closedby="any""#));
    assert!(t.click(rf_testkit::Target::Point(2.0, 2.0)).has("closed"), "closedby=any: a press outside closes it");
    let mut t = Test::open(&page(r#"closedby="none""#));
    assert!(!t.key(Key::Escape).has("closed"), "closedby=none: Escape does not close it");
    let mut t = Test::open(&page(""));
    assert!(t.key(Key::Escape).has("closed"), "Escape closes it");
}

/// A page of the preset is light like a browser's page: its form controls
/// have the light colors, unless the page chose the dark side.
#[test]
fn form_controls_of_the_preset_follow_the_color_scheme() {
    let page = r#"<link rel="preset" href="html"><div><input id="cb" type="checkbox" checked></div>"#;
    let fill = |t: &Test| t.ui.layout(t.ui.select("check-box").unwrap()[0]).unwrap().style.paint.background;
    let mut t = Test::open(page);
    t.update();
    assert_eq!(fill(&t), 0xFF2F_6FE0, "a checked box is blue on a light page");
    let root = t.ui.context().root().unwrap();
    assert!(t.ui.has_class(root, "light"));
    // the app chose the dark side
    rf_widgets::skin::set_scheme(&mut t.ui, rf_widgets::skin::Scheme::Dark);
    t.update();
    assert!(!t.ui.has_class(root, "light"));
    assert_eq!(fill(&t), 0xFF4A_8CFF);
    // a page with its own side keeps it
    let mut t = Test::open(r#"<link rel="preset" href="html"><div class="dark"><input type="checkbox"></div>"#);
    t.update();
    let root = t.ui.context().root().unwrap();
    assert!(!t.ui.has_class(root, "light"));
}

/// As in browsers: the button widget centers its content while its display
/// is its own, in every skin; `display: flex` from the app makes it a plain
/// flex container whose content starts at the left.
#[test]
fn a_flex_button_does_not_center_its_content() {
    use rf_widgets::skin::{self, Skin};
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<div>
  <button id="switch" style="display:flex; align-items:center; width:44px; height:26px; padding:2px; border:1.5px solid"><div id="knob" style="width:19px;height:19px"></div></button>
  <button id="plain" style="width:44px; height:26px; padding:2px; border:1.5px solid"><div id="dot" style="width:19px;height:19px"></div></button>
</div>"#,
    );
    for s in [None, Some(Skin::Default), Some(Skin::Slate), Some(Skin::Harbor), Some(Skin::Tokyo), Some(Skin::Mono)] {
        if let Some(s) = s {
            skin::set(&mut t.ui, s).unwrap();
        }
        t.update();
        let x = |t: &Test, outer: &str, inner: &str| t.rect_of(t.by_id(inner)).x - t.rect_of(t.by_id(outer)).x;
        // (the border of 1.5px is 1px at a pixel scale of 1, as in Chromium)
        assert_eq!(x(&t, "switch", "knob"), 3.0, "{s:?}");
        assert_eq!(x(&t, "plain", "dot"), 12.5, "{s:?}");
    }
}

/// As on the web: a select with no `selected` option chooses its first
/// option that is not disabled, shows it, and its value reads it. A
/// disabled option that is `selected` still shows, as a prompt.
#[test]
fn a_select_chooses_its_first_option() {
    let t = Test::open(
        r#"<link rel="preset" href="html">
<div>
  <select id="month"><option>March</option><option>April</option></select>
  <select id="skip"><option disabled>Pick</option><option value="b">B</option></select>
  <select id="prompt"><option value="" disabled selected>Day</option><option>1</option></select>
  <select id="later"><option value="a">A</option><option value="b" selected>B</option></select>
</div>"#,
    );
    let shown = |id: &str| {
        let text = t.ui.context().node(t.by_id(id)).unwrap().children[0];
        t.ui.shown_text(text)
    };
    assert_eq!(select::value(&t.ui, t.by_id("month")), "March");
    assert_eq!(select::index(&t.ui, t.by_id("month")), Some(0));
    assert_eq!(shown("month"), "March");
    assert_eq!(select::value(&t.ui, t.by_id("skip")), "b");
    assert_eq!(shown("skip"), "B");
    assert_eq!(select::value(&t.ui, t.by_id("prompt")), "");
    assert_eq!(shown("prompt"), "Day");
    assert_eq!(select::value(&t.ui, t.by_id("later")), "b");
}

/// As in browsers, a select is as wide as its widest option, whichever
/// option is chosen (Chromium sizes a menu list by its widest option
/// label, plus its padding and border). In a grid with `fr` columns the
/// select's min-content is the column's automatic minimum: the birthday
/// row of a sign-up page (day, month, year in `1fr 1.5fr 1.2fr`) gives
/// the month column the width of "September", and the other two share
/// what is left by their `fr`.
#[test]
fn a_select_is_as_wide_as_its_widest_option() {
    let days: String = (1..=31).map(|d| format!("<option>{d}</option>")).collect();
    let years: String = (1925..=2010).rev().map(|y| format!("<option>{y}</option>")).collect();
    let months: String = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"].iter().map(|m| format!("<option>{m}</option>")).collect();
    let page = format!(
        r#"<link rel="preset" href="html">
<style>
  .dmy {{ width: 320px; display: grid; grid-template-columns: 1fr 1.5fr 1.2fr; gap: 6px }}
  .f {{ display: flex; align-items: center; height: 48px; padding: 0; border: 1.5px solid #888888 }}
  .f select {{ flex: 1; min-width: 0; height: 100%; padding: 0 32px 0 12px; border: none; font-size: 17px; appearance: none }}
  .row {{ display: flex; align-items: flex-start; gap: 4px }}
</style>
<div>
  <div class="dmy">
    <div class="f" id="fd"><select placeholder="Day">{days}</select></div>
    <div class="f" id="fm"><select placeholder="Month">{months}</select></div>
    <div class="f" id="fy"><select placeholder="Year">{years}</select></div>
  </div>
  <div style="display: flex"><span id="sept" style="font-size: 17px">September</span></div>
  <div class="row">
    <select id="short"><option>A</option><option>A much longer option</option></select>
    <select id="long"><option>A much longer option</option><option>A</option></select>
  </div>
</div>"#
    );
    let t = Test::open(&page);
    let w = |id: &str| t.rect_of(t.by_id(id)).width;
    // the chosen option does not change the width
    assert_eq!(w("short"), w("long"));
    // the month: "September" with the select's padding (12 + 32) and the
    // field's border (2 x 1: 1.5px is 1px at a pixel scale of 1, as in
    // Chromium), wider than its share of 1.5fr
    let month = w("sept") + 44.0 + 2.0;
    let share = (320.0 - 12.0) / 3.7 * 1.5;
    assert!(month > share, "{month} {share}");
    assert!((w("fm") - month).abs() < 0.02, "{} {month}", w("fm"));
    let fr = (320.0 - 12.0 - month) / 2.2;
    assert!((w("fd") - fr).abs() < 0.02 && (w("fy") - 1.2 * fr).abs() < 0.02, "{} {} {fr}", w("fd"), w("fy"));
}

/// A button with `display: contents` (the button widget) has no box of its
/// own: its children are laid out as children of the box around it, and a
/// click on them still clicks the button. Chromium: in a grid of two
/// columns (300 px) the picture is the first item at 10, 10 (40 x 40), the
/// next div the second item at 160; a rule's size and padding on the
/// button do nothing. In a block the picture is in a line at the start.
#[test]
fn a_button_with_display_contents_has_no_box() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px">
  <style>
    button { width: 171px; height: 171px; padding: 10px }
    .face { display: contents }
    .grid { display: grid; grid-template-columns: 1fr 1fr; width: 300px }
  </style>
  <div class="grid">
    <button id="b1" class="face" on-click="face"><svg id="av" viewBox="0 0 4 4" width="40" height="40"><rect width="4" height="4"/></svg></button>
    <div id="after" style="height: 30px">x</div>
  </div>
  <div id="blk"><button id="b2" class="face"><svg id="av2" viewBox="0 0 4 4" width="40" height="40"><rect width="4" height="4"/></svg></button></div>
</body>"#,
    );
    let r = |t: &Test, id: &str| {
        let r = t.rect_of(t.by_id(id));
        (r.x, r.y, r.width, r.height)
    };
    assert_eq!(r(&t, "av"), (10.0, 10.0, 40.0, 40.0));
    assert_eq!(r(&t, "after").0, 160.0);
    let (x, y, w, _) = r(&t, "av2");
    assert_eq!((x, w), (10.0, 40.0));
    assert!(y >= 50.0, "{y}");
    // (the button is not 171 x 171: it has no box)
    assert!(r(&t, "b1").2 < 171.0);
    t.click(id("av")).expect("face");
}

/// A button with `display: contents` around a face (litty's profile):
/// it draws nothing of its own (no skin, no box), its children are laid out
/// in the flex row around it as on the web, and a click on the face clicks
/// it. Chromium: the face (171 x 171) centered in the 380 px row; the
/// button has no box. The page is drawn as the same page with a `div`
/// with `display: contents` in its place.
#[test]
fn a_contents_button_draws_nothing_of_its_own() {
    const PAGE: &str = r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px">
  <style>
    .row { display: flex; justify-content: center; width: 380px }
    .face-btn { display: contents; cursor: pointer }
    .face { position: relative; display: grid; place-items: center; border-radius: 999px; background: #444 }
  </style>
  <div class="row"><TAG id="b" class="face-btn" on-click="face"><span id="f" class="face" style="width: 171px; height: 171px"><div style="width: 84px; height: 84px; background: #c33"></div></span></TAG></div>
</body>"#;
    let mut t = Test::open(&PAGE.replace("TAG", "button"));
    let mut d = Test::open(&PAGE.replace("TAG", "div"));
    let f = t.rect_of(t.by_id("f"));
    assert_eq!((f.x, f.y, f.width, f.height), (114.5, 10.0, 171.0, 171.0));
    let (a, b) = (t.ui.render(420, 200, 1.0), d.ui.render(420, 200, 1.0));
    let mut differ = 0;
    for y in 0..a.height() {
        for x in 0..a.width() {
            differ += (a.pixel(x, y) != b.pixel(x, y)) as usize;
        }
    }
    assert_eq!(differ, 0, "the button draws nothing of its own");
    t.click(id("f")).expect("face");
}

/// With the widgets, every form control of HTML is its widget and gives
/// no warning; HTML's `menu` is a list (a `ul`), not the widgets' popup
/// menu; the options in an `optgroup` are the select's options.
#[test]
fn html_elements_with_the_widgets() {
    let mut ui = renderfi::Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html">
<form>
  <input type="checkbox"><input type="radio" name="r"><input type="range">
  <select id="sel"><optgroup label="g"><option>one</option><option selected>two</option></optgroup></select>
  <input list="l"><datalist id="l"><option value="x"></option></datalist>
  <progress value="1" max="2"></progress><meter value="0.5"></meter>
  <menu id="menu"><li id="item">a</li></menu>
</form>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    let ctx = ui.context();
    let menu = ui.find("menu").unwrap();
    assert_eq!(ctx.atom_name(ctx.registry().get(ctx.node(menu).unwrap().ty).unwrap().name).unwrap().to_string(), "ul");
    assert_eq!(ui.layout(ui.find("item").unwrap()).unwrap().rect.x, ui.layout(menu).unwrap().rect.x + 40.0);
    assert_eq!(ui.get(ui.find("sel").unwrap(), "value").unwrap(), Value::from("two"));
}

/// The boxes of every node under `id`, in tree order, as (type, x, y,
/// width, height).
fn boxes_under(t: &Test, id: &str) -> Vec<(String, f32, f32, f32, f32)> {
    let ctx = t.ui.context();
    let mut out = Vec::new();
    let mut stack = vec![t.by_id(id)];
    while let Some(n) = stack.pop() {
        let node = ctx.node(n).unwrap();
        let name = ctx.atom_name(ctx.registry().get(node.ty).unwrap().name).unwrap().to_string();
        if let Some(l) = t.ui.layout(n) {
            out.push((name, l.rect.x, l.rect.y, l.rect.width, l.rect.height));
        }
        stack.extend(node.children.iter().rev());
    }
    out
}

/// On a page of the HTML preset with no reset, HTML elements are content
/// boxes as in a browser, but the widgets keep their own boxes: a select
/// and a checkbox are border boxes (as in Chromium), and the parts of a
/// select, a combo-box and a date picker are as before (a select is at
/// least its line and border high, as in Chromium).
#[test]
fn widgets_on_a_page_keep_their_boxes() {
    let t = Test::open(
        r#"<link rel="preset" href="html">
<body>
  <style>.s { width: 200px; padding: 20px; border: 1px solid black }</style>
  <div id="d" class="s"></div>
  <select id="sel" class="s"><option>March</option><option>April</option></select>
  <select id="plain"><option>March</option><option>April</option></select>
  <input id="cb" class="s" type="checkbox">
  <input id="combo" list="l"><datalist id="l"><option>a</option></datalist>
  <input id="date" type="date">
</body>"#,
    );
    assert_eq!(format!("{:?}", boxes_under(&t, "d")), r#"[("div", 0.0, 0.0, 242.0, 42.0)]"#, "a div is a content box");
    // (the boxes before the preset had browser box-sizing)
    let before = [
        // (a select with padding is its line, the padding and the border high, as in Chromium; its own 13.33 px font, gap 617)
        ("sel", r#"[("select", 0.0, 42.0, 200.0, 60.0), ("select-text", 21.0, 63.0, 140.6667, 18.0), ("svg", 165.6667, 65.33335, 13.3333, 13.3333), ("option", 0.0, 42.0, 0.0, 0.0), ("option", 0.0, 42.0, 0.0, 0.0)]"#),
        ("plain", r#"[("select", 204.0, 62.0, 70.80205, 20.0), ("select-text", 213.0, 63.0, 39.46875, 18.0), ("svg", 256.46875, 65.33335, 13.3333, 13.3333), ("option", 204.0, 62.0, 0.0, 0.0), ("option", 204.0, 62.0, 0.0, 0.0)]"#),
        // (a checkbox with appearance: auto leaves out the padding and the border, as in Chromium: 200 x 13,
        // with a margin of 3px 3px 3px 4px)
        ("cb", r#"[("checkbox", 283.0, 64.0, 200.0, 13.0), ("check-box", 283.0, 64.0, 13.0, 13.0), ("svg", 281.5, 62.5, 16.0, 16.0), ("check-label", 283.0, 64.0, 0.0, 0.0)]"#),
        // (gap 592: the combo-box and the date picker are their line and border high, and
        // the text of the field starts at the padding, as in a text input)
        // (empty, it sits on the baseline of its line as a field with text does: as the
        // select before it, as in Chromium)
        ("combo", r#"[("combo-box", 490.0, 62.0, 156.0, 20.0), ("combo-input", 491.0, 63.0, 134.0, 18.0), ("combo-arrow", 625.0, 63.0, 18.0, 18.0), ("option", 490.0, 62.0, 0.0, 0.0)]"#),
        // (the field has the control's font, 13.33 px, as the combo-box has (gap 617): before
        // gap 592 it was 12 px monospace)
        ("date", r#"[("date-picker", 0.0, 103.0, 156.0, 22.0), ("date-input", 1.0, 104.0, 134.0, 20.0), ("date-button", 135.0, 105.0, 18.0, 18.0)]"#),
    ];
    for (id, want) in before {
        assert_eq!(format!("{:?}", boxes_under(&t, id)), want, "#{id}");
    }
}

/// The text field of a prompt dialog is an `input` the widgets make: it
/// stays a border box on a page of the HTML preset, whose `input` is a
/// content box.
#[test]
fn a_prompt_field_on_a_page_is_a_border_box() {
    let mut t = Test::open(r#"<link rel="preset" href="html"><body><input id="page"></body>"#);
    t.app.prompt(&mut t.ui, "Rename", "Name:", "Cube", "rename").unwrap();
    t.update();
    let field = t.ui.editing().expect("the field has the focus");
    let content_box = |n| t.ui.layout(n).unwrap().style.layout.content_box;
    assert!(!content_box(field), "the prompt's field");
    assert!(content_box(t.by_id("page")), "the page's input");
}

/// An input type that is a widget binds both ways, with `value={bind x}`
/// (as React writes it) or `text={bind x}`: what the user types or picks
/// writes the signal in the web's form (a date `YYYY-MM-DD`, a time
/// `HH:MM`, a color `#rrggbb`), and a new value of the signal shows in
/// the widget. A signal that holds text keeps text (a number input's
/// value is text on the web); one that holds a number keeps a number.
#[test]
fn input_widgets_bind_both_ways() {
    let mut ui = rf_testkit::TestApp::widgets_ui();
    for (k, v) in [("d", "1996-01-02"), ("d2", "2000-05-05"), ("t", "09:30"), ("ns", "4"), ("c", "#3366cc"), ("m", "2026-11"), ("w", "2026-W48"), ("dl", "2026-11-28T09:30")] {
        ui.set_data(k, v);
    }
    ui.set_data("n", 2.5);
    ui.set_data("r", 50);
    let mut t = rf_testkit::TestApp::with_widgets(
        ui,
        r##"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px">
  <input id="d" type="date" style="width: 200px" text={bind d}>
  <input id="d2" type="date" style="width: 200px" value={bind d2}>
  <input id="t" type="time" value={bind t}>
  <input id="n" type="number" step="0.5" value={bind n}>
  <input id="ns" type="number" step="1" value={bind ns}>
  <input id="r" type="range" min="0" max="100" step="1" value={bind r}>
  <input id="c" type="color" value={bind c}>
  <input id="c0" type="color" value={bind fresh}>
  <input id="m" type="month" value={bind m}>
  <input id="w" type="week" value={bind w}>
  <input id="dl" type="datetime-local" value={bind dl}>
</body>"##,
        (800.0, 600.0),
    );
    let data = |t: &Test, k: &str| t.ui.data(k).cloned().unwrap_or(Value::Null);
    let value = |t: &Test, n: &str| t.ui.get(t.by_id(n), "value").unwrap();
    // the signals' values are the widgets' values
    assert_eq!([value(&t, "d"), value(&t, "d2"), value(&t, "t")], [Value::from("1996-01-02"), Value::from("2000-05-05"), Value::from("09:30")]);
    assert_eq!(number::value(&t.ui, t.by_id("n")), 2.5);
    assert_eq!(color::to_hex(color::value(&t.ui, t.by_id("c"))), "#3366cc");
    t.expect(css("#d date-input")).value("1996-01-02");
    // typing a date: the signal has it as soon as it is a whole date
    t.fill(css("#d date-input"), "1990-08-0");
    assert_eq!(data(&t, "d"), Value::from("1996-01-02"), "not a whole date yet");
    t.type_text("1");
    assert_eq!(data(&t, "d"), Value::from("1990-08-01"));
    t.expect(css("#d date-input")).value("1990-08-01");
    t.fill(css("#d2 date-input"), "2024-02-29");
    assert_eq!(data(&t, "d2"), Value::from("2024-02-29"));
    // picking a day in the calendar
    t.click(css("#d date-button"));
    assert!(t.popup().is_some(), "the calendar is open");
    t.click(css("calendar-day:not(.outside)").has_text("15"));
    assert_eq!(data(&t, "d"), Value::from("1990-08-15"));
    // a new value of the signal shows in the widget and its field
    t.ui.set_data("d", "2001-02-03");
    t.frame();
    assert_eq!(value(&t, "d"), Value::from("2001-02-03"));
    t.expect(css("#d date-input")).value("2001-02-03");
    // a time: Up on the hour field
    t.click(css("#t .hour"));
    t.key(Key::Up);
    assert_eq!(data(&t, "t"), Value::from("10:30"));
    t.ui.set_data("t", "18:05");
    t.frame();
    assert_eq!(value(&t, "t"), Value::from("18:05"));
    // numbers and a range: the arrow keys step them
    t.focus(&css("#n"));
    t.key(Key::Up);
    assert_eq!(data(&t, "n"), Value::Float(3.0));
    t.focus(&css("#ns"));
    t.key(Key::Up);
    assert_eq!(data(&t, "ns"), Value::from("5"), "a text signal keeps text");
    t.focus(&css("#r"));
    t.key(Key::Up);
    assert_eq!(t.ui.get(t.by_id("r"), "value").unwrap(), Value::Float(51.0));
    assert!(matches!(data(&t, "r"), Value::Int(51) | Value::Float(51.0)), "{:?}", data(&t, "r"));
    t.ui.set_data("r", 20);
    t.frame();
    assert_eq!(t.ui.get(t.by_id("r"), "value").unwrap(), Value::Float(20.0));
    // a color: text in the web's form, also for a signal that had no value
    let c = t.by_id("c");
    color::set_value(&mut t.ui, c, 0xFFFF_0000).unwrap();
    t.frame();
    assert_eq!(data(&t, "c"), Value::from("#ff0000"));
    t.ui.set_data("c", "#00ff00");
    t.frame();
    assert_eq!(color::to_hex(color::value(&t.ui, c)), "#00ff00");
    assert!(matches!(data(&t, "fresh"), Value::String(s) if s.starts_with('#')), "{:?}", data(&t, "fresh"));
    // month, week and datetime-local are text fields: value is their text
    for (n, typed) in [("m", "2027-01"), ("w", "2027-W02"), ("dl", "2027-01-05T08:15")] {
        assert_eq!(t.ui.get(t.by_id(n), "text").unwrap(), data(&t, n));
        t.fill(id(n), typed);
        assert_eq!(data(&t, n), Value::from(typed), "{n}");
    }
}

/// A bound `maxlength` stops typing as a written one does.
#[test]
fn a_bound_maxlength_stops_typing() {
    let mut ui = rf_testkit::TestApp::widgets_ui();
    ui.set_data("short", true);
    let mut t = rf_testkit::TestApp::with_widgets(
        ui,
        r#"<link rel="preset" href="html"><body><input id="i" maxlength="4"> <input id="i2" maxlength={short ? "4" : "12"}></body>"#,
        (800.0, 600.0),
    );
    t.expect_no_problems();
    for n in ["i", "i2"] {
        t.click(id(n));
        t.type_text("123456");
        t.expect(id(n)).value("1234");
    }
}

/// The keyboard hints of a field that is a widget (`<input type="number">`
/// is a number-field): the widget's inner text field is edited, the
/// attributes are on the widget, and the hints come from there.
#[test]
fn a_search_field_asks_for_the_search_key_without_capitals() {
    let mut t = Test::open(r##"<box><search-field id="s" placeholder="Filter"/><search-field id="t" autocapitalize="words"/></box>"##);
    let hints = |t: &mut Test, sel: &str| {
        let inner = t.ui.select(sel).unwrap().first().copied().expect("the search field has an input");
        t.ui.focus(Some(inner));
        t.ui.update(800.0, 600.0);
        t.ui.text_input_hints().expect("the input takes text")
    };
    let h = hints(&mut t, "#s search-input");
    assert_eq!((h.keyboard, h.enter, h.capitalize), (renderfi::Keyboard::Search, renderfi::EnterKey::Search, renderfi::Capitalize::None));
    // the page's own value wins
    assert_eq!(hints(&mut t, "#t search-input").capitalize, renderfi::Capitalize::Words);
}

#[test]
fn a_number_input_asks_for_the_decimal_keyboard() {
    let mut t = Test::open(
        r##"<link rel="preset" href="html">
<form id="f">
  <input id="num" type="number" enterkeyhint="done" value="2">
</form>"##,
    );
    assert_eq!(ty(&t, "num"), "number-field");
    let field = t.by_id("num");
    // typing a number edits the widget's `number-editor`, a text field
    let inner = t.ui.select("#num number-editor").unwrap().first().copied().expect("the number field has an editor");
    assert_ne!(inner, field);
    t.ui.focus(Some(inner));
    t.ui.update(800.0, 600.0);
    let hints = t.ui.text_input_hints().expect("the inner field takes text");
    assert_eq!((hints.keyboard, hints.enter), (renderfi::Keyboard::Decimal, renderfi::EnterKey::Done));
}

/// A number input shows its value as written (`2.50`), as Chromium does,
/// and keeps a typed text the same way; a step shows the number.
#[test]
fn a_number_input_keeps_the_written_text() {
    let mut t = Test::open(
        r##"<link rel="preset" href="html">
<form id="f">
  <input id="num" name="n" type="number" step="0.01" value="2.50">
</form>"##,
    );
    let shown = |t: &Test| t.ui.get(t.ui.select("#num number-value").unwrap()[0], "text").unwrap().as_str().unwrap().to_string();
    assert_eq!(shown(&t), "2.50");
    assert_eq!(number::value(&t.ui, t.by_id("num")), 2.5);
    assert_eq!(t.ui.form_data(t.by_id("f")), [("n".to_string(), "2.50".to_string())]);
    // typing (a click starts it): the editor starts with the written text,
    // and a new text stays as typed
    t.click(id("num"));
    assert_eq!(number::editor_text(&t.ui, t.by_id("num")).as_deref(), Some("2.50"));
    t.press("Ctrl+A");
    t.type_text("3.10");
    t.key(Key::Enter);
    assert_eq!(number::value(&t.ui, t.by_id("num")), 3.1);
    assert_eq!(shown(&t), "3.10");
    // a step is a new number: shown as a number
    t.key(Key::Up);
    assert_eq!(shown(&t), "3.11");
    t.key(Key::Down);
    assert_eq!(shown(&t), "3.1", "the written text is gone after a step");
    // a written text, then a new value from the app: the number shows
    let num = t.by_id("num");
    t.ui.set(num, "written", "3.10").unwrap();
    t.update();
    assert_eq!(shown(&t), "3.10");
    t.ui.set(num, "value", 4.0).unwrap();
    t.update();
    assert_eq!(shown(&t), "4", "the app's value replaces the written text");
}

/// Enter in a number input submits its form, as in Chromium: with the
/// typed number, and by HTML's implicit submission (a form with no
/// submit button and two text or number fields is not submitted).
#[test]
fn enter_in_a_number_input_submits_its_form() {
    let mut t = Test::open(
        r##"<link rel="preset" href="html">
<div>
<form id="one" on-submit="sent"><input id="num" name="n" type="number" value="2"></form>
<form id="two" on-submit="sent2"><input id="a" name="a" type="number" value="1"><input name="b" value="x"></form>
<form id="three" on-submit="sent3"><input id="c" name="c" type="number" value="1"><input name="d" value="x"><button>Go</button></form>
</div>"##,
    );
    let submits = |a: &[renderfi::Action]| a.iter().filter(|a| a.event == "submit").map(|a| (a.name.to_string(), a.payload.as_str().unwrap_or("").to_string())).collect::<Vec<_>>();
    // typing a number, then Enter: the form sends the typed number
    t.click(id("num"));
    assert!(number::editor_text(&t.ui, t.by_id("num")).is_some(), "a click starts typing");
    t.press("Ctrl+A");
    t.type_text("7");
    let a = t.key(Key::Enter).0;
    assert_eq!(submits(&a), [("sent".to_string(), "n=7".to_string())]);
    // Enter on the focused field while not typing: a submit too
    t.ui.focus(Some(t.by_id("num")));
    t.update();
    let a = t.key(Key::Enter).0;
    assert_eq!(submits(&a), [("sent".to_string(), "n=7".to_string())]);
    // two fields and no submit button: nothing
    t.click(id("a"));
    let a = t.key(Key::Enter).0;
    assert_eq!(submits(&a), []);
    // a submit button: the form goes
    t.click(id("c"));
    let a = t.key(Key::Enter).0;
    assert_eq!(submits(&a), [("sent3".to_string(), "c=1&d=x".to_string())]);
}

/// A date field takes its font, color and letter spacing from the page's
/// rules as a text field does (Litty gap 592: it was monospace), and the
/// page's `:focus` style, not a skin box, shows the focus.
#[test]
fn a_date_input_takes_the_font_and_color_of_the_page() {
    let t = Test::open(
        r#"<link rel="preset" href="html">
<body>
  <style>
    .text-input { font: 15px "Noto Serif", serif; font-weight: 600; letter-spacing: 1px; color: #123456; width: 220px }
    .text-input:focus { outline: none; box-shadow: 0 0 0 3px #ff0000 }
  </style>
  <input id="t" class="text-input" type="text" value="x">
  <input id="d" class="text-input" type="date" value="2026-12-03">
</body>"#,
    );
    for p in ["font-family", "font-size", "font-weight", "letter-spacing", "color"] {
        let want = t.computed(&css("#t"), p);
        assert_eq!(t.computed(&css("#d"), p), want, "the picker {p}");
        assert_eq!(t.computed(&css("#d date-input"), p), want, "the field {p}");
    }
}

/// The picker has `:focus` while its field is typed in: a page's rule
/// shows the focus (and `outline: none` turns the skin's ring off), the
/// skin's ring shows when the page has no rule; both as on a text input.
#[test]
fn a_date_input_shows_the_page_focus_style() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<body>
  <style>
    .text-input { width: 220px }
    .text-input:focus { outline: none; box-shadow: 0 0 0 3px #ff0000 }
  </style>
  <input id="t" class="text-input" type="text">
  <input id="d" class="text-input" type="date">
  <input id="plain" type="date">
</body>"#,
    );
    let shadow = |t: &Test, sel: &str| t.ui.format_value(&t.computed(&css(sel), "box-shadow"));
    let none = shadow(&t, "#d");
    t.focus(&css("#d date-input"));
    t.frame();
    assert!(t.is_focused(&css("#d")));
    let page = shadow(&t, "#t");
    t.focus(&css("#t"));
    t.frame();
    let page_text = shadow(&t, "#t");
    t.focus(&css("#d date-input"));
    t.frame();
    assert_ne!(shadow(&t, "#d"), none, "the page's focus style reaches the date field");
    assert_eq!(shadow(&t, "#d"), page_text, "as a text input has it ({page})");
    assert!(shadow(&t, "#d").contains("255") || shadow(&t, "#d").contains("ff0000"), "{}", shadow(&t, "#d"));
    // no rule of the page: the skin's ring (the same as a button's)
    t.focus(&css("#plain date-input"));
    t.frame();
    assert!(!shadow(&t, "#plain").is_empty() && shadow(&t, "#plain") != "none", "{}", shadow(&t, "#plain"));
}

/// Gap 592: the focus of a control with an inner field is the control's,
/// as in a browser. While its inner part takes the keys, the control (the
/// element the page wrote) has `:focus`, `:focus-visible` and
/// `:focus-within`, and the inner part matches none of them: a page's
/// `:focus-visible { box-shadow: ... }` draws no ring round it. The keys
/// still reach the inner part.
#[test]
fn the_focus_of_a_control_is_on_the_control() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<body>
  <style>
    :focus-visible { box-shadow: 0 0 0 2px white, 0 0 0 4px black }
    :focus-within { outline: 1px solid red }
  </style>
  <input id="d" type="date" value="2026-12-03">
  <input id="c" list="fruits">
  <datalist id="fruits"><option value="Apple"></option><option value="Pear"></option></datalist>
  <input id="n" type="number" value="3">
  <input id="tm" type="time" value="07:30">
</body>"#,
    );
    let is = |t: &Test, sel: &str, pseudo: &str| t.ui.matches(t.ui.select(sel).unwrap()[0], pseudo).unwrap();
    for (host, ty_name, inner) in [("d", "date-picker", "#d date-input"), ("c", "combo-box", "#c combo-input"), ("n", "number-field", "#n number-editor"), ("tm", "time-picker", "#tm time-segment.minute")] {
        assert_eq!(ty(&t, host), ty_name);
        let host = format!("#{host}");
        t.focus(&css(inner));
        t.frame();
        assert_eq!(t.ui.focused(), t.ui.select(inner).unwrap().first().copied(), "{inner} takes the keys");
        for pseudo in [":focus", ":focus-within"] {
            assert!(is(&t, &host, pseudo), "{host} matches {pseudo}");
            assert!(!is(&t, inner, pseudo), "{inner} does not match {pseudo}");
        }
        assert!(!is(&t, inner, ":focus-visible"), "{inner} does not match :focus-visible");
        let ring = t.ui.format_value(&t.computed(&css(inner), "box-shadow"));
        assert!(!ring.contains("4px") && !ring.contains(" 4"), "no page ring round {inner}: {ring}");
    }
    // the focused segment of a time picker is shown by its class
    let seg = |t: &Test, c: &str| t.ui.select(&format!("#tm time-segment.{c}")).unwrap()[0];
    assert!(t.ui.has_class(seg(&t, "minute"), "focused"));
    t.key(Key::Left);
    assert!(t.ui.has_class(seg(&t, "hour"), "focused"));
    assert!(!t.ui.has_class(seg(&t, "minute"), "focused"));
    assert!(is(&t, "#tm", ":focus"), "the picker keeps the focus");
    t.key(Key::Up);
    assert_eq!(t.ui.get(t.by_id("tm"), "value").unwrap().as_str(), Some("08:30"), "the keys reach the segment");
}

/// Gap 592: a page's rules for every node (`*`) or for `input` do not
/// break the inner field of a date field or a combo-box: it keeps its box
/// and takes typed text. A date field with padding is its line, the
/// padding and the border high, as a text input (Chromium: 48 and 46 for
/// 12 px padding, a 1 px border and a 20 px line: the control's own 13.33 px font, gap 617).
#[test]
fn page_rules_for_all_nodes_do_not_break_inner_fields() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<body style="margin: 0; font: 16px sans-serif">
  <style>
    *, *::before, *::after { box-sizing: border-box; margin: 0; padding: 0; border: 0 solid; min-width: 0 }
    input { padding: 20px; border: 3px solid red; background: red }
    .f { width: 280px; padding: 12px; border: 1px solid #ccc; line-height: 1.5 }
  </style>
  <input id="t" class="f" type="text" value="1996-01-02">
  <input id="d" class="f" type="date" value="1996-01-02">
  <input id="c" class="f" list="fruits">
  <datalist id="fruits"><option value="Apple"></option></datalist>
</body>"#,
    );
    let rect = |t: &Test, sel: &str| t.rect_of(t.ui.select(sel).unwrap()[0]);
    let (d, inner) = (rect(&t, "#d"), rect(&t, "#d date-input"));
    assert_eq!((d.width, d.height), (280.0, 48.0), "the date field");
    assert_eq!((inner.x - d.x, inner.y - d.y, inner.height), (13.0, 13.0, 22.0), "its inner field");
    let (c, cin) = (rect(&t, "#c"), rect(&t, "#c combo-input"));
    assert_eq!(c.height, rect(&t, "#t").height, "the combo-box is as tall as the text input");
    assert_eq!(cin.x - c.x, 13.0, "the text of the combo-box starts where the padding ends");
    // the inner field takes typed text
    t.focus(&css("#d date-input"));
    t.key(Key::End);
    t.key(Key::Backspace);
    t.type_text("5");
    t.key(Key::Enter);
    assert_eq!(t.ui.get(t.by_id("d"), "value").unwrap().as_str(), Some("1996-01-05"));
}

/// Gap 604: the page's rules for `input` reach every `<input>`, whatever
/// widget shows it, as in a browser: type selectors, attributes (the
/// `type` is kept), descendants, `:is()`, the form pseudo-classes and
/// `:nth-of-type()`. A skin's `input` stays the text field's: the skin
/// styles the widgets by their own names.
#[test]
fn page_input_rules_reach_every_input() {
    let mut t = Test::open(
        r##"<link rel="preset" href="html">
<style>
  input { border-width: 3px; border-style: solid }
  input[type=number] { padding-left: 7px }
  form input[name="day"] { padding-left: 9px }
  :is(input, select)[required] { border-left-width: 5px }
  input:required:invalid { border-right-width: 6px }
  input:checked { padding-left: 4px }
  input:disabled { padding-top: 2px }
  input:nth-of-type(3) { margin-left: 11px }
  meter { margin-left: 12px }
  input:placeholder-shown { margin-right: 14px }
  input::placeholder { color: #ff0000 }
</style>
<form>
  <input id="text">
  <input id="num" type="number" value="1">
  <input id="day" name="day" type="date" required>
  <input id="cb" type="checkbox" checked>
  <input id="range" type="range" disabled>
  <input id="city" list="cities" placeholder="City">
  <datalist id="cities"><option value="Berlin"></option></datalist>
  <meter id="m" value="0.5"></meter>
</form>"##,
    );
    let px = |t: &Test, n: &str, p: &str| t.ui.format_value(&t.computed(&css(&format!("#{n}")), p));
    for n in ["text", "num", "day", "cb", "range", "city"] {
        assert_eq!(px(&t, n, "border-top-width"), "3px", "{n}: input {{ border-width: 3px }}");
    }
    // the type is kept for attribute selectors
    assert_eq!(t.ui.get(t.by_id("num"), "type").unwrap(), Value::from("number"));
    assert_eq!(px(&t, "num", "padding-left"), "7px");
    assert_eq!(px(&t, "day", "padding-left"), "9px");
    assert_eq!(px(&t, "day", "border-left-width"), "5px", ":is(input, select)[required]");
    // (the validity comes from rf-app-kit's forms; here it is set as they set it)
    let day = t.by_id("day");
    t.ui.set(day, "validity", "invalid").unwrap();
    t.update();
    assert_eq!(px(&t, "day", "border-right-width"), "6px", "input:required:invalid");
    assert_eq!(px(&t, "cb", "padding-left"), "4px", ":checked");
    assert_eq!(px(&t, "range", "padding-top"), "2px", ":disabled");
    assert_eq!(px(&t, "day", "margin-left"), "11px", "the third input of its parent");
    assert_eq!(px(&t, "m", "margin-left"), "12px", "a meter is a progress widget");
    assert_eq!(px(&t, "city", "margin-right"), "14px", ":placeholder-shown");
    // querySelectorAll finds them by the HTML name too; the widget keeps its own name
    assert_eq!(t.ui.select("form input").unwrap().len(), 6);
    assert_eq!(t.ui.select("date-picker").unwrap(), [t.by_id("day")]);
    // the page's display does not undo the widget's inside: a block date field is still a row
    t.ui.set_stylesheet("page2", "input { display: block }").unwrap();
    t.update();
    let parts: Vec<_> = t.ui.select("#day > *").unwrap().iter().map(|&p| t.rect_of(p)).filter(|r| r.height > 0.0).collect();
    assert!(parts.len() >= 2 && parts.windows(2).all(|w| w[1].x >= w[0].x + w[0].width - 0.01), "{parts:?}");
    // a skin's `input` is the text field only
    rf_widgets::skin::set_css(&mut t.ui, "input { margin-top: 13px }").unwrap();
    t.update();
    assert_eq!(px(&t, "text", "margin-top"), "13px");
    for n in ["num", "day", "cb", "city"] {
        assert_ne!(px(&t, n, "margin-top"), "13px", "{n}: the skin's input rule");
    }
}

/// Gap 604: an `<input type="date">` in a component's template is an
/// `input` for the page's rules in every instance (the instances are
/// copies of the first).
#[test]
fn input_rules_reach_inputs_in_components() {
    let t = Test::open(
        r##"<link rel="preset" href="html">
<style>input { border-width: 4px; border-style: solid }</style>
<component name="when-field">
  <label>When <input type="date"></label>
</component>
<div>
  <when-field id="a"></when-field>
  <when-field id="b"></when-field>
</div>"##,
    );
    let pickers = t.ui.select("date-picker").unwrap();
    assert_eq!(pickers.len(), 2);
    for p in pickers {
        assert_eq!(t.ui.layout(p).expect("laid out").style.layout.border.top, 4.0);
    }
}
