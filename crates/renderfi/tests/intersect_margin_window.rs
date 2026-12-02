//! `intersect-margin` with the window as the view (no `intersect-root`):
//! the document scrolls, and the margin grows the window (gap 402).

use renderfi::{ScrollBehavior, ScrollOptions, Ui, Value};

const W: f32 = 412.0;
const H: f32 = 839.0;

/// The page of the probe: a marker 1 px high at y 1500.
fn page(margin: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let src = format!(
        r#"<link rel="preset" href="html">
<body style="margin: 0">
<div style="height: 1500px"></div><div id="m" style="height: 1px" in-view intersect-margin="{margin}" intersect-threshold="0"></div><div style="height: 3000px"></div>
</body>"#
    );
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    frames(&mut ui, W, H);
    ui
}

fn frames(ui: &mut Ui, w: f32, h: f32) {
    for _ in 0..3 {
        ui.update(w, h);
    }
}

fn near(ui: &Ui) -> bool {
    ui.get(ui.find("m").unwrap(), "in-view").unwrap() == Value::Bool(true)
}

fn scroll(ui: &mut Ui, y: f32) {
    let root = ui.context().root().unwrap();
    assert!(ui.scroll_to(root, ScrollOptions { y: Some(y), behavior: ScrollBehavior::Instant, ..Default::default() }));
    frames(ui, W, H);
}

#[test]
fn the_margin_grows_the_window() {
    // Chromium (rootMargin 1200px): near, as 1500 < 839 + 1200
    assert!(near(&page("1200px")));
    assert!(!near(&page("")));
    assert!(!near(&page("600px")), "1500 > 839 + 600");
}

#[test]
fn percent_margins_are_of_the_window_size_and_follow_resize() {
    let mut ui = page("0px 0px 100% 0px");
    assert!(near(&ui), "1500 < 839 + 839");
    frames(&mut ui, W, 700.0);
    assert!(!near(&ui), "1500 > 700 + 700");
    frames(&mut ui, W, H);
    assert!(near(&ui));
}

#[test]
fn the_margin_follows_the_scroll_and_each_side_counts() {
    let mut ui = page("0px 0px 600px 0px");
    assert!(!near(&ui), "839 + 600 < 1500");
    scroll(&mut ui, 100.0);
    assert!(near(&ui), "100 + 839 + 600 > 1500");
    scroll(&mut ui, 0.0);
    assert!(!near(&ui));
    // the top margin keeps a marker near that is above the window
    let mut ui = page("1200px 0px 0px 0px");
    assert!(!near(&ui));
    scroll(&mut ui, 2500.0);
    assert!(near(&ui), "the marker is 1000 above the window, margin 1200");
    scroll(&mut ui, 2900.0);
    assert!(!near(&ui), "1400 above");
}
