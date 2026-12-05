//! Boxes of litty's pages (a React app, its DOM captured from Chromium)
//! with the HTML preset, reduced to small cases (more of season_tests.rs).
//! The numbers are Chromium's (its font is another one: widths that come
//! from the text are compared with each other, not with Chromium's).

use crate::*;

fn load(src: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w, h);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

/// A change made to both UIs.
type Step = Box<dyn Fn(&mut Ui)>;

/// Each step on `page`: an update equals a full build.
fn steps_like_full_builds(page: &str, w: f32, h: f32, steps: &[Step]) {
    let mut inc = load(page, w, h);
    let mut full = load(page, w, h);
    for (k, step) in steps.iter().enumerate() {
        step(&mut inc);
        step(&mut full);
        inc.update(w, h);
        full.frame.invalidate();
        full.update(w, h);
        for n in inc.context().tree().iter().map(|n| n.id).collect::<Vec<_>>() {
            let (a, b) = (inc.layout(n), full.layout(n));
            assert_eq!(a.is_some(), b.is_some(), "step {k}: {n:?} has a layout");
            if let (Some(a), Some(b)) = (a, b) {
                assert_eq!(a.rect, b.rect, "step {k}: rect of {n:?}");
            }
        }
        assert_eq!(inc.dump_tree(), full.dump_tree(), "step {k}: dump");
    }
}

/// An inline-flex span with a gap: a span "250", then the words
/// " earned" (litty's invite count); the same without the space.
const FLEX_TEXT: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px sans-serif">
  <span id="a" style="display: inline-flex; gap: 4px"><span id="n">250</span> earned</span><br>
  <span id="b" style="display: inline-flex; gap: 4px"><span>250</span>earned</span><br>
  <span id="c" style="display: inline-flex; gap: 4px"> earned <span>250</span></span><br>
  <span id="d" style="display: inline-flex; gap: 4px">earned<span>250</span></span>
</body>"#;

/// The words of a flex row between its boxes are an item of their own, a
/// line: a space at its start collapses, as one at its end does.
/// Chromium: .a and .b both 66.19 wide (renderfi had 73.06 and 69.67).
#[test]
fn a_space_at_the_start_of_a_flex_item_of_words_goes() {
    let ui = load(FLEX_TEXT, 412.0, 900.0);
    assert_eq!(rect(&ui, "a").2, rect(&ui, "b").2, "{:?} {:?}", rect(&ui, "a"), rect(&ui, "b"));
    assert_eq!(rect(&ui, "c").2, rect(&ui, "d").2, "{:?} {:?}", rect(&ui, "c"), rect(&ui, "d"));
    let (a, n) = (rect(&ui, "a"), rect(&ui, "n"));
    assert!(a.2 > n.2 + 4.0 + 20.0, "{a:?}");
}

/// The words gain and lose their spaces: an update equals a full build.
#[test]
fn a_flex_item_of_words_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("n").unwrap(), "text", "1250 ").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(FLEX_TEXT, 412.0, 900.0, &steps);
}

/// Headings in a centred column, each at most 9em wide: a line break in
/// the text with `white-space: pre-line`, `pre-wrap`, `pre`, a `<br>`, and
/// the same text with `white-space: normal` (litty's contest intro).
const BREAKS: &str = "<link rel=\"preset\" href=\"html\" bindings><body style=\"margin: 0\">
  <style>.col { display: flex; flex-direction: column; align-items: center; width: 412px } h1 { margin: 0; max-width: 9em; font: 900 36px sans-serif; text-align: center }</style>
  <div class=\"col\"><h1 id=\"line\" style=\"white-space: pre-line\">Season 7
Episode 22</h1></div>
  <div class=\"col\"><h1 id=\"wrap\" style=\"white-space: pre-wrap\">Season 7
Episode 22</h1></div>
  <div class=\"col\"><h1 id=\"pre\" style=\"white-space: pre\">Season 7
Episode 22</h1></div>
  <div class=\"col\"><h1 id=\"br\">Season 7<br>Episode 22</h1></div>
  <div class=\"col\"><h1 id=\"normal\">Season 7
Episode 22</h1></div>
  <div class=\"col\"><h1 id=\"one\">Episode 22</h1></div>
  <div class=\"col\"><h1 id=\"wide\" style=\"white-space: pre-line; max-width: 11em\">Season 7
Episode 22</h1></div>
</body>";

/// A line break that `white-space` keeps is a forced break, also when the
/// box is as wide as its content: the heading is as wide as its widest
/// line. Chromium: the pre-line heading 190.08 wide (the widest line), not
/// the 324 of its max-width (renderfi had 324: the line break was a
/// space). With `white-space: normal` the line break is a space.
#[test]
fn a_kept_line_break_is_a_forced_break() {
    let ui = load(BREAKS, 412.0, 900.0);
    let one = rect(&ui, "one");
    for id in ["line", "wrap", "pre", "br"] {
        let r = rect(&ui, id);
        assert_eq!(r.2, one.2, "{id}: as wide as its widest line: {r:?} {one:?}");
        assert_eq!(r.3, 2.0 * one.3, "{id}: two lines: {r:?}");
    }
    // (room for both lines on one: the break still holds)
    let wide = rect(&ui, "wide");
    assert_eq!((wide.2, wide.3), (one.2, 2.0 * one.3), "{wide:?}");
    let normal = rect(&ui, "normal");
    assert_eq!(normal.2, 324.0, "the break is a space: the words wrap at 9em: {normal:?}");
}

/// The white-space changes: an update equals a full build.
#[test]
fn kept_line_breaks_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("line").unwrap(), "white-space: normal").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("normal").unwrap(), "white-space: pre-line").unwrap()),
        Box::new(|ui| ui.set(ui.find("one").unwrap(), "text", "Episode\n22").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("line").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(BREAKS, 412.0, 900.0, &steps);
}

/// A story paragraph of litty: a `<repeat>` of runs in a 300 px `p`, the
/// same runs written out, and in a `display: contents` span.
const RUNS: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 16px sans-serif; width: 300px">
<p id="p1"><span id="w1">Jack ended things. If you missed it, </span><span id="w2">we covered the plan for Jack</span><span id="w3"> after episode 15.</span></p>
<p id="p2"><repeat each={runs}><span class="r">{item.text}</span></repeat></p>
<p id="p3"><span style="display: contents"><span id="c1">Jack ended things. If you missed it, </span><span>we covered the plan for Jack</span><span> after episode 15.</span></span></p>
</body>"#;

fn runs(texts: &[(&str, &str)]) -> Vec<Row> {
    texts.iter().map(|(k, t)| Row::new(*k).with("text", *t)).collect()
}

const THREE: [(&str, &str); 3] = [("a", "Jack ended things. If you missed it, "), ("b", "we covered the plan for Jack"), ("c", " after episode 15.")];

/// The spans a `<repeat>` makes in a paragraph are pieces of its text, as
/// the same spans written out are: they share lines and break inside
/// their words. Chromium: "…missed it, we covered" / "the plan for Jack
/// after episode 15." (renderfi had a line for each span, each at x 0).
#[test]
fn the_rows_of_a_repeat_in_a_paragraph_flow_in_its_lines() {
    let mut ui = load(RUNS, 300.0, 400.0);
    ui.set_list("runs", runs(&THREE));
    ui.update(300.0, 400.0);
    let rows: Vec<NodeId> = ui.select(".r").unwrap();
    assert_eq!(rows.len(), 3);
    let (p1, p2) = (rect(&ui, "p1"), rect(&ui, "p2"));
    assert_eq!(p2.3, p1.3, "as many lines: {p1:?} {p2:?}");
    for (k, w) in ["w1", "w2", "w3"].iter().enumerate() {
        let (a, b) = (rect(&ui, w), ui.layout(rows[k]).unwrap().rect);
        assert_eq!((b.x, b.y - p2.1, b.width, b.height), (a.0, a.1 - p1.1, a.2, a.3), "row {k}");
    }
}

/// The list changes: rows come, go, move and change their text; an
/// update equals a full build.
#[test]
fn the_rows_of_a_repeat_in_a_paragraph_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_list("runs", runs(&THREE))),
        Box::new(|ui| ui.set_list("runs", runs(&[THREE[2], THREE[0], THREE[1]]))),
        Box::new(|ui| ui.set_list("runs", runs(&[THREE[0], THREE[1]]))),
        Box::new(|ui| ui.set_list("runs", runs(&[THREE[0], ("d", " and more words "), THREE[1], THREE[2]]))),
        Box::new(|ui| ui.set_list("runs", runs(&[("a", "Jack ended "), ("d", " things"), THREE[2]]))),
        Box::new(|ui| ui.set_list("runs", Vec::new())),
    ];
    steps_like_full_builds(RUNS, 300.0, 400.0, &steps);
}

/// A span that holds only an inline svg, a picture or an inline-block,
/// in a grid and as a block; the same box with display: block.
const STRUT: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0">
  <div style="display: grid; place-items: center; width: 200px; height: 100px"><span id="e" style="font-size: 48px; line-height: 1"><svg viewBox="0 0 10 10" width="40" height="40"><rect width="10" height="10"/></svg></span></div>
  <div><span id="f" style="display: block; font-size: 48px; line-height: 1"><svg viewBox="0 0 10 10" width="40" height="40"><rect width="10" height="10"/></svg></span></div>
  <div><span id="g" style="display: block; font-size: 48px; line-height: 1"><span style="display: inline-block; width: 40px; height: 40px"></span></span></div>
  <div><span id="h" style="display: block; font-size: 48px; line-height: 1"><svg style="display: block" viewBox="0 0 10 10" width="40" height="40"><rect width="10" height="10"/></svg></span></div>
</body>"#;

/// A span with only an inline box in it is a line: the strut of its font
/// takes part, the box sits on the baseline. Chromium: 40 x 48 in the
/// grid, 48 high as a block (renderfi had the svg alone, 40); a block svg
/// is out of the line: 40.
#[test]
fn a_span_with_only_an_inline_box_keeps_its_strut() {
    let ui = load(STRUT, 412.0, 900.0);
    assert_eq!((rect(&ui, "e").2, rect(&ui, "e").3), (40.0, 48.0), "{:?}", rect(&ui, "e"));
    assert_eq!(rect(&ui, "f").3, 48.0, "{:?}", rect(&ui, "f"));
    assert_eq!(rect(&ui, "g").3, 48.0, "{:?}", rect(&ui, "g"));
    assert_eq!(rect(&ui, "h").3, 40.0, "{:?}", rect(&ui, "h"));
}

/// The svg goes block and back, the font size changes: an update equals a
/// full build.
#[test]
fn a_span_with_only_an_inline_box_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("e").unwrap(), "font-size: 20px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h").unwrap(), "display: inline").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("e").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("h").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(STRUT, 412.0, 900.0, &steps);
}

/// Spans next to each other in a block, with no loose text between them:
/// a price "Free" and " · Sold out", with spans, a link, and a `<text>`.
const SOLD: &str = r#"<link rel="preset" href="html" bindings><body style="margin: 0; font: 13px sans-serif">
  <p id="p"><span id="a1">Free</span><span id="b1"> · Sold out</span></p>
  <div id="d"><span id="a2">Free</span><span id="b2"> · Sold out</span></div>
  <div id="t"><span id="a3">Free</span><text id="b3">{" · Sold out"}</text></div>
  <div id="l"><a id="a4" href="x">Free</a> <span id="b4">· Sold out</span></div>
</body>"#;

/// They share one line, and a span that starts with a space keeps it, as
/// in a paragraph and in Chromium; renderfi gave each span a line of its
/// own.
#[test]
fn spans_in_a_block_share_a_line() {
    let ui = load(SOLD, 412.0, 900.0);
    let (p, b1) = (rect(&ui, "p"), rect(&ui, "b1"));
    for (div, a, b) in [("d", "a2", "b2"), ("t", "a3", "b3")] {
        let (d, a, b) = (rect(&ui, div), rect(&ui, a), rect(&ui, b));
        assert_eq!((b.0, b.1, b.2), (a.0 + a.2, a.1, b1.2), "{div}: {a:?} {b:?}");
        assert_eq!(d.3, p.3, "{div}: one line");
    }
    let (a4, b4) = (rect(&ui, "a4"), rect(&ui, "b4"));
    assert_eq!(b4.1, a4.1, "the link and the span share the line");
    assert!(b4.0 > a4.0 + a4.2 + 2.0, "with the space between them: {a4:?} {b4:?}");
}

/// The spans change their words and display: an update equals a full
/// build.
#[test]
fn spans_in_a_block_update_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set(ui.find("b2").unwrap(), "text", "  sold").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a2").unwrap(), "display: block").unwrap()),
        Box::new(|ui| ui.set(ui.find("b3").unwrap(), "text", "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("a2").unwrap(), "").unwrap()),
    ];
    steps_like_full_builds(SOLD, 412.0, 900.0, &steps);
}
