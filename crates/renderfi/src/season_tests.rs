//! Boxes of litty's season page (a React app, its DOM captured from
//! Chromium) with the HTML preset, reduced to small cases. The numbers
//! are Chromium's (its font is another one: widths that come from the
//! text are compared with each other, not with Chromium's).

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

/// The ad among the episode cards: a button with `display: block` and an
/// absolute tag in an aside with a width and an aspect ratio.
const AD: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px sans-serif">
  <style>
    .ad { position: relative; overflow: hidden; width: 232px; aspect-ratio: 2 / 3 }
    .ad-body { position: relative; display: block; width: 100%; height: 100%; padding: 0; border: 0 }
    .ad-media { position: relative; display: block; width: 100%; height: 100% }
    .ad-tag { position: absolute; top: 8px; right: 8px; padding: 2px 6px }
  </style>
  <aside id="ad" class="ad"><button id="b" type="button" class="ad-body"><span id="m" class="ad-media"></span></button><span id="t" class="ad-tag">Ad</span></aside>
</body>"#;

/// A button with `display: block` is a block-level box: with only an
/// absolute tag around it, it is a box of the aside, not a box in a line
/// (it was 0 x 0). Chromium: the button and its media 232 x 348 at 0, 0
/// in the 232 x 348 aside; the tag 8 px from its top right corner.
#[test]
fn a_block_button_among_absolute_boxes_is_a_block() {
    let ui = load(AD, 412.0, 900.0);
    assert_eq!(rect(&ui, "ad"), (0.0, 0.0, 232.0, 348.0));
    assert_eq!(rect(&ui, "b"), (0.0, 0.0, 232.0, 348.0));
    assert_eq!(rect(&ui, "m"), (0.0, 0.0, 232.0, 348.0));
    let t = rect(&ui, "t");
    assert_eq!(t.1, 8.0);
    assert!((t.0 + t.2 - 224.0).abs() < 0.01, "{t:?}");
}

/// The button's display goes between block and inline-block, the tag
/// goes and comes: an update equals a full build.
#[test]
fn a_block_button_updates_like_a_full_build() {
    let steps: Vec<Step> = vec![
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: inline-block; width: 50%; height: 40px").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("t").unwrap(), "position: static").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("b").unwrap(), "display: flow-root").unwrap()),
        Box::new(|ui| ui.set_style(ui.find("t").unwrap(), "").unwrap()),
        Box::new(|ui| ui.destroy(ui.find("t").unwrap()).unwrap()),
    ];
    steps_like_full_builds(AD, 412.0, 900.0, &steps);
}
