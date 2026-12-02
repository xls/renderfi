//! The baseline of a flex or grid box whose text is its anonymous item is
//! where that item is drawn: moved by `align-items` (gap 360). An
//! inline-flex chip that centres its words is then as high as its line,
//! with no room above it.

use crate::*;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 13.333px sans-serif">
<style>
.chip { display: inline-flex; align-items: center; height: 24px; padding: 0 8px; border: 1px solid; font: 800 11px sans-serif }
.cc { position: absolute; top: 4px; left: 4px }
</style>
<div style="position: relative; height: 60px"><span id="a" class="cc"><span id="c" class="chip">×2</span></span></div>
<div id="l"><span id="c2" class="chip">×2</span> words</div>
</body>"#;

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn a_chip_that_centres_its_words_sits_on_its_line_by_them() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    let (a, c) = (rect(&ui, "a"), rect(&ui, "c"));
    // Chromium: the span as high as the chip (26), the chip at its top
    assert_eq!((c.1, c.3), (a.1, 26.0), "{}", ui.dump_tree());
    assert_eq!(a.3, 26.0);
    // in a line of words: the line as high as the chip, the chip at its top
    let (l, c2) = (rect(&ui, "l"), rect(&ui, "c2"));
    assert_eq!((c2.1, l.3), (l.1, 26.0), "{}", ui.dump_tree());
}
