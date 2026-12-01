//! Gap 120: a `<show>` that shows nothing is no flex or grid item and
//! gives no baseline: an inline-flex box whose first child is such a show
//! sits in its line as without it (the probe `inline-flex-show.rfml` has
//! Chromium's numbers). Here: a show that turns empty and back updates
//! like a page built from the start, and text and presses reach what is
//! inside a show.

use renderfi::Ui;
use rf_testkit::{TestApp, css};

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px/1.4 sans-serif">
<div style="width: 300px"><span><b id="b1">Bake Off</b><span id="f1" style="font-size: 11px; display: inline-flex; align-items: baseline"><show when={ep}><span id="ep" style="font-size: 20px">Ep 2</span></show><span>Recap</span><span>30m ago</span></span></span></div>
<div style="width: 300px"><span><b id="b2">Bake Off</b><span id="f2" style="font-size: 11px; display: inline-grid; grid-auto-flow: column"><show when={ep}><span style="font-size: 20px">Ep 2</span></show><span>Recap</span></span></span></div>
</body>"#;

fn page(ep: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("ep", ep);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    ui
}

fn y(ui: &Ui, sel: &str) -> f32 {
    ui.layout(ui.select(sel).unwrap()[0]).unwrap().rect.y
}

#[test]
fn a_show_that_turns_empty_and_back_updates_like_a_full_layout() {
    let mut ui = page(false);
    let (f1, f2) = (y(&ui, "#f1"), y(&ui, "#f2"));
    for ep in [true, false, true, false] {
        ui.set_data("ep", ep);
        ui.update(400.0, 200.0);
        let full = page(ep);
        assert_eq!(ui.dump_tree(), full.dump_tree(), "ep = {ep}");
    }
    // (empty again: as at the start)
    assert_eq!((y(&ui, "#f1"), y(&ui, "#f2")), (f1, f2));
    // (with the big first item shown, its baseline is the box's: the box
    // is placed by it, not by its top)
    let shown = page(true);
    assert!(y(&shown, "#f1") < f1, "{} {f1}", y(&shown, "#f1"));
}

#[test]
fn text_and_presses_reach_what_is_inside_a_show() {
    let markup = r#"<link rel="preset" href="html"><body style="margin: 0">
      <div style="display: flex; gap: 4px"><show when={on}><span class="chip chip--onair">On air</span></show><span>after</span></div>
      <header style="display: flex"><show when={on}><button id="back" on-click="back">Back</button></show></header>
    </body>"#;
    let mut ui = Ui::new();
    ui.set_data("on", true);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    let mut app = TestApp::new(ui, (), (400.0, 200.0));
    app.advance(0.1);
    assert_eq!(app.text(&css(".chip--onair")), "On air");
    assert!(app.click(css("#back")).has("back"), "the press reaches the button");
}

/// Gap 172: an empty item in a flex or grid row aligned to the baseline
/// has no baseline of its own: its bottom sits on the words' baseline
/// (Chromium: the dots' bottom at the baseline of the text beside them).
#[test]
fn an_empty_item_sits_on_the_baseline_by_its_bottom() {
    for display in ["display: flex; align-items: baseline", "display: grid; grid-auto-flow: column; align-items: baseline"] {
        let markup = format!(
            r#"<link rel="preset" href="html"><body style="margin: 10px; font: 16px sans-serif">
              <div style="{display}; gap: 6px; padding: 6px 0; width: 280px"><span id="a">Paid with</span><span id="dots" style="flex: 1; border-bottom: 2px dotted #000"></span><b>Your wallet</b></div>
            </body>"#
        );
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&markup).unwrap();
        ui.set_root(root).unwrap();
        ui.update(300.0, 100.0);
        let a = ui.layout(ui.select("#a").unwrap()[0]).unwrap();
        let baseline = a.rect.y + a.text.as_ref().unwrap().lines[0].baseline;
        let dots = ui.layout(ui.select("#dots").unwrap()[0]).unwrap().rect;
        assert_eq!(dots.height, 2.0, "{display}");
        assert!((dots.y + dots.height - baseline).abs() < 0.01, "{display}: the bottom {} on the baseline {baseline}", dots.y + dots.height);
    }
}
