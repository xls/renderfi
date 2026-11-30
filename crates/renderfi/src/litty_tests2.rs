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
const FLEX_TEXT: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 13px sans-serif">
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
