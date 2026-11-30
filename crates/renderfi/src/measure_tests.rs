//! Tests of text measured without a layout pass (measure.rs): the numbers
//! are those of a span laid out with the same style, in an app and on a
//! page of the HTML preset.

use crate::*;

/// The size layout gave `node`.
fn laid(ui: &Ui, node: NodeId) -> (f32, f32) {
    let r = ui.layout(node).unwrap().rect;
    (r.width, r.height)
}

fn measure(ui: &Ui, text: &str, style: &str) -> TextMeasure {
    ui.measure_text(&MeasureTextInfo { text, style, ..Default::default() }).unwrap()
}

/// An app: a root that sets a font, and spans below it, each as wide as
/// its text.
fn app(spans: &[(&str, &str)]) -> (Ui, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "font-size: 20px; flex-direction: column; align-items: flex-start").unwrap();
    let kids = spans
        .iter()
        .map(|(text, style)| {
            let n = ui.add(Some(root), "span", style).unwrap();
            ui.set(n, "text", *text).unwrap();
            n
        })
        .collect();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    (ui, kids)
}

#[test]
fn the_numbers_are_those_of_a_span_with_the_style() {
    let cases = [
        ("Hello world", ""),
        ("Wide title", "font-size: 31px; font-weight: bold"),
        ("Spaced out", "letter-spacing: 1.5px; text-transform: uppercase"),
        ("mono 0123", "font-family: mono; font-size: 13px"),
        ("Relative", "font-size: 1.3em; line-height: 1.6"),
        ("Root units", "font-size: 0.9rem; letter-spacing: 0.1em"),
        ("Italic", "font-style: italic; font-family: \"No Such Font\", sans-serif"),
    ];
    let (ui, kids) = app(&cases);
    for ((text, style), node) in cases.iter().zip(kids) {
        let m = measure(&ui, text, style);
        assert_eq!((m.width, m.height), laid(&ui, node), "{text:?} with {style:?}");
        assert_eq!(m.line_count, 1);
        assert!(m.baseline > 0.0 && m.baseline < m.height, "{m:?}");
    }
}

#[test]
fn a_font_shorthand_is_the_same_as_its_longhands() {
    let (ui, kids) = app(&[("Fitted title", "font: italic 600 22px/1.5 mono")]);
    let short = measure(&ui, "Fitted title", "italic 600 22px/1.5 mono");
    let long = measure(&ui, "Fitted title", "font-style: italic; font-weight: 600; font-size: 22px; line-height: 1.5; font-family: mono");
    assert_eq!(short, long);
    assert_eq!((short.width, short.height), laid(&ui, kids[0]));
    assert_eq!(short.height, 33.0, "22px x 1.5");
}

#[test]
fn wrapped_lines_are_those_of_a_text_in_a_box_that_wide() {
    let text = "The quick brown fox jumps over the lazy dog and runs away";
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "font-size: 16px; flex-direction: column; align-items: flex-start").unwrap();
    let col = ui.add(Some(root), "box", "width: 150px; flex-direction: column; align-items: flex-start").unwrap();
    let t = ui.add_text(col, text, "line-height: 20px").unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let m = ui.measure_text(&MeasureTextInfo { text, style: "line-height: 20px", max_width: Some(150.0), ..Default::default() }).unwrap();
    // (the box of wrapped text fills the room, as on the web: the width
    // measured is that of the widest line)
    assert_eq!(m.height, laid(&ui, t).1);
    assert_eq!(ui.layout(t).unwrap().text.as_ref().map(|tl| tl.lines.len() as u32), Some(m.line_count));
    assert!(m.line_count > 2 && m.height == 20.0 * m.line_count as f32, "{m:?}");
    assert!(m.width <= 150.0);
    // nowrap keeps one line, as white-space does on the span
    let one = ui.measure_text(&MeasureTextInfo { text, style: "line-height: 20px", max_width: Some(150.0), white_space: WhiteSpace::Nowrap, ..Default::default() }).unwrap();
    assert_eq!((one.line_count, one.height), (1, 20.0));
    assert_eq!(one, ui.measure_text(&MeasureTextInfo { text, style: "line-height: 20px; white-space: nowrap", max_width: Some(150.0), ..Default::default() }).unwrap());
    // a line break in the text is a line
    assert_eq!(measure(&ui, "one\ntwo", "").line_count, 2);
}

#[test]
fn the_text_inherits_from_the_parent_it_names() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let card = ui.add(Some(root), "box", "font-size: 28px; letter-spacing: 2px; flex-direction: column; align-items: flex-start").unwrap();
    let span = ui.add(Some(card), "span", "font-weight: bold").unwrap();
    ui.set(span, "text", "In a card").unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let m = ui.measure_text(&MeasureTextInfo { text: "In a card", style: "font-weight: bold", parent: Some(card), ..Default::default() }).unwrap();
    assert_eq!((m.width, m.height), laid(&ui, span));
    assert!(measure(&ui, "In a card", "font-weight: bold").width < m.width, "the root's font is smaller");
}

#[test]
fn on_a_page_of_the_html_preset_the_numbers_are_chromiums_units() {
    let page = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><body id="body" style="font-family: sans-serif; font-size: 16px">
<div style="display: flex; flex-direction: column; align-items: flex-start">
  <span id="a" style="font: 600 18px/1.4 sans-serif; letter-spacing: 0.3px">Love Island</span>
  <span id="b" style="font-size: 0.86em; line-height: 1.21">Small print here</span>
</div>
</body></html>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    let body = Some(ui.find("body").unwrap());
    for (id, text, style) in [("a", "Love Island", "font: 600 18px/1.4 sans-serif; letter-spacing: 0.3px"), ("b", "Small print here", "font-size: 0.86em; line-height: 1.21")] {
        let node = ui.find(id).unwrap();
        let m = ui.measure_text(&MeasureTextInfo { text, style, parent: body, ..Default::default() }).unwrap();
        assert_eq!((m.width, m.height), laid(&ui, node), "#{id}");
        assert_eq!(m.width * 64.0, (m.width * 64.0).round(), "1/64 px");
    }
}

#[test]
fn a_style_is_kept_and_the_layout_comes_from_the_text_cache() {
    let (ui, _) = app(&[]);
    let first = measure(&ui, "Again and again", "font-size: 18px");
    let hits = ui.frame.text_cache().borrow().stats().hits;
    assert_eq!(measure(&ui, "Again and again", "font-size: 18px"), first);
    assert_eq!(ui.frame.text_cache().borrow().stats().hits, hits + 1);
}

#[test]
fn a_bad_style_is_the_error() {
    let (ui, _) = app(&[]);
    assert!(ui.measure_text(&MeasureTextInfo { text: "x", style: "font-sise: 12px", ..Default::default() }).is_err());
    assert!(ui.measure_text(&MeasureTextInfo { text: "x", style: "font-size: big", ..Default::default() }).is_err());
    assert!(ui.measure_text(&MeasureTextInfo { text: "x", style: "", parent: Some(NodeId(12345)), ..Default::default() }).is_err());
    let empty = measure(&ui, "", "");
    assert_eq!((empty.width, empty.line_count), (0.0, 1));
}
