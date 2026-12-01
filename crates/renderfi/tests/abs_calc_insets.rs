//! Gap 271: an absolute box whose containing block is above its parent
//! (a web page: the parent has no `position`) is placed by insets with
//! `calc()` of a percentage and a length, also with a `var()`, and by
//! `min()`, `max()` and `clamp()`, as by a plain percent: against that
//! block. They were read as `auto`.

use renderfi::Ui;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
  <style>
    :root { --space-5: 20px }
    .box { position: relative; width: 372px; height: 100px }
    .t { position: absolute; top: 10px; right: 12px; height: 20px }
    .a { left: calc(100% * 81 / 256 + var(--space-5)) }
    .b { left: calc(31.640625% + 20px) }
    .c { left: max(31.640625%, 10px) }
    .d { left: 31.640625% }
  </style>
  <div class="box"><div><span id="a" class="t a">a</span></div></div>
  <div class="box"><div style="display: flex"><span id="b" class="t b">b</span></div></div>
  <div class="box"><div><div><span id="c" class="t c">c</span></div></div></div>
  <div class="box"><div><span id="d" class="t d">d</span></div></div>
  <div class="box"><div>words <span id="e" class="t a">e</span></div></div>
</body>"#;

#[test]
fn calc_insets_place_a_box_against_a_block_above_its_parent() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    let pct = 372.0 * 81.0 / 256.0;
    for (id, left, k) in [("a", pct + 20.0, 0.0), ("b", pct + 20.0, 1.0), ("c", pct, 2.0), ("d", pct, 3.0), ("e", pct + 20.0, 4.0)] {
        let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
        assert!((r.x - left).abs() < 0.01, "{id}: {r:?}");
        assert!((r.x + r.width - 360.0).abs() < 0.01, "{id}: {r:?}");
        assert_eq!(r.y, k * 100.0 + 10.0, "{id}");
    }
}
