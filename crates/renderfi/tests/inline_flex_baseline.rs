//! Gap 272: the baseline of an inline-flex box whose first item is in an
//! anonymous text (its label in spans) is that item's baseline, at its
//! place in the box. The anonymous text has no box there (`display:
//! contents`): its rect is the one around its items, and theirs count from
//! its corner. The line then is as high as with the label as bare text.
//! Chromium's numbers are in the web probe `inline-flex-negative-margin.rfml`.

use renderfi::Ui;

fn page(label: &str, margin: &str) -> Ui {
    let src = format!(
        r#"<link rel="preset" href="html"><body style="margin: 0; font: 16px/1.5 sans-serif">
  <div id="wrap" style="width: 200px"><button id="b" style="display: inline-flex; align-items: center; min-height: 44px; margin-block: {margin}; padding: 0; border: 0; font: 11px/1 sans-serif">{label}</button></div>
</body>"#
    );
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn a_label_in_spans_sits_on_the_line_as_bare_text_does() {
    for margin in ["-12px", "0px", "4px"] {
        let bare = page("All 5", margin);
        let spans = page("<span>All<span> 5</span></span>", margin);
        assert_eq!(rect(&spans, "wrap").3, rect(&bare, "wrap").3, "{margin}: the line");
        assert_eq!(rect(&spans, "b").1, rect(&bare, "b").1, "{margin}: the button");
    }
    // negative margins: the margin box (20 high) fits in the 24 px line
    assert_eq!(rect(&page("<span>All<span>5</span></span>", "-12px"), "wrap").3, 24.0);
}
