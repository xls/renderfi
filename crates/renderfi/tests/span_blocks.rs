//! Gap 111: a span that is an item of a flex or grid container and holds
//! a block-level box (a grid span, a flex span, a span with `display:
//! block`) is a block container, as CSS blockifies it: the box fills the
//! item's width. Chromium's numbers are in the web probes
//! (`grid-in-flex-item-span.rfml`, `box-span-in-item-span.rfml`); here an
//! update after a change gives what a page built from the start gives.

use renderfi::Ui;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px/20px sans-serif">
  <style>.grid { display: grid } .flex { display: flex } .block { display: block } .gone { display: none }</style>
  <div style="display: flex; flex-direction: column; width: 277px">
    <span id="l1"><span id="g1" class={k}><span>Recap</span><span>Who is running it</span></span></span>
    <span id="l2"><span id="g2" class="grid"><span>Two</span></span><show when={words}><span id="w">and words</span></show></span>
  </div>
  <div style="display: grid; grid-template-columns: 130px 130px">
    <span id="l3"><span id="g3" class={k}><span>Grid item</span></span></span>
  </div>
</body>"#;

fn page(k: &str, words: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("k", k);
    ui.set_data("words", words);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(412.0, 400.0);
    ui
}

/// The layout box of `sel` (none: not shown).
fn rect(ui: &Ui, sel: &str) -> Option<(f32, f32, f32, f32)> {
    let r = ui.layout(ui.select(sel).unwrap()[0])?.rect;
    Some((r.x, r.y, r.width, r.height))
}

#[test]
fn a_grid_span_fills_the_span_it_is_in() {
    let ui = page("grid", false);
    assert_eq!(rect(&ui, "#g1"), Some((0.0, 0.0, 277.0, 40.0)), "two rows of 20");
    assert_eq!(rect(&ui, "#l1"), Some((0.0, 0.0, 277.0, 40.0)));
    assert_eq!(rect(&ui, "#g2").map(|r| r.2), Some(277.0));
    assert_eq!(rect(&ui, "#g3").map(|r| r.2), Some(130.0));
}

#[test]
fn a_change_of_the_inner_display_updates_like_a_full_layout() {
    let mut ui = page("grid", false);
    for (k, words) in [("plain", false), ("flex", false), ("block", true), ("gone", true), ("grid", false), ("plain", true), ("grid", true)] {
        ui.set_data("k", k);
        ui.set_data("words", words);
        ui.update(412.0, 400.0);
        let full = page(k, words);
        for sel in ["#l1", "#g1", "#l2", "#g2", "#l3", "#g3"] {
            assert_eq!(rect(&ui, sel), rect(&full, sel), "{sel} after k = {k}, words = {words}");
        }
        assert_eq!(ui.dump_tree(), full.dump_tree(), "k = {k}, words = {words}");
    }
}
