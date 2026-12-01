//! Gap 182: the box of an inline element (`getBoundingClientRect`) and its
//! background cover its own letters, not an inline-block, inline-flex or
//! button that follows it in the line. A box inside the element counts.
//! Chromium's numbers are in the web probe `inline-b-before-inline-flex.rfml`.

use renderfi::Ui;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px/20px sans-serif">
  <div style="width: 380px"><span id="who"><b id="b1" style="background: #fc0">Love Island</b><span id="f1" style="display: inline-flex; font-size: 9px"><span>Recap</span></span></span><button id="x" style="width: 44px; height: 20px">x</button></div>
  <div style="width: 380px"><b id="b2" style="background: #fc0">Love Island</b></div>
  <div style="width: 380px"><b id="b3" style="background: #fc0">Love Island<span id="f3" style="display: inline-block; width: 30px">x</span></b> more</div>
  <div style="width: 380px"><b id="b4" style="background: #fc0">Love Island</b><span style="display: inline-block; width: 30px">x</span> more</div>
</body>"#;

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn page() -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

#[test]
fn a_piece_box_ends_before_a_box_that_follows_it() {
    let ui = page();
    let (b1, b2, f1, x) = (rect(&ui, "b1"), rect(&ui, "b2"), rect(&ui, "f1"), rect(&ui, "x"));
    assert_eq!(b1.2, b2.2, "as wide as the same words alone");
    assert!((f1.0 - (b1.0 + b1.2)).abs() < 1.0, "the box right after it: {b1:?} {f1:?}");
    // the span around both ends with the inline-flex, not with the button
    let who = rect(&ui, "who");
    assert!((who.0 + who.2 - (f1.0 + f1.2)).abs() < 1.0, "{who:?} {f1:?}");
    assert!(who.0 + who.2 <= x.0 + 0.5, "{who:?} {x:?}");
    // followed by words after the box
    assert_eq!(rect(&ui, "b4").2, b2.2);
}

#[test]
fn a_box_inside_the_piece_counts() {
    let ui = page();
    let (b3, f3) = (rect(&ui, "b3"), rect(&ui, "f3"));
    assert!(b3.0 + b3.2 >= f3.0 + f3.2 - 0.5, "{b3:?} {f3:?}");
}

#[test]
fn the_background_stops_at_the_letters() {
    let mut ui = page();
    let (b1, f1) = (rect(&ui, "b1"), rect(&ui, "f1"));
    let img = ui.render(400, 300, 1.0);
    // (above the letters of the smaller text in the inline-flex)
    let y = (b1.1 + 3.0) as u32;
    assert_eq!(img.pixel((b1.0 + b1.2 / 2.0) as u32, y) & 0xFF_FFFF, 0xffcc00);
    assert_eq!(img.pixel((f1.0 + f1.2 / 2.0) as u32, y) & 0xFF_FFFF, 0xffffff, "no background under the inline-flex");
}
