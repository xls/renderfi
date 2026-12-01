//! Gap 110: an `id` written by an expression inside an inline svg, and the
//! `url(#..)` and `href="#.."` that point at it. The bound values are
//! attributes of the picture: a mask, a clip path, a gradient and a `use`
//! find the element, and a new value makes the picture again.

use renderfi::{Row, Ui};

/// The page with the HTML preset, laid out at `w` x `h`.
fn page(markup: &str, setup: impl FnOnce(&mut Ui), w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    setup(&mut ui);
    let src = format!("<link rel=\"preset\" href=\"html\"><body style=\"margin: 0; background: #00f\">{markup}</body>");
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(w, h);
    assert!(ui.take_warnings().is_empty());
    ui
}

fn pixel(ui: &mut Ui, w: f32, h: f32, x: u32, y: u32) -> u32 {
    ui.render(w as u32, h as u32, 1.0).pixel(x, y) & 0xff_ffff
}

/// A 40 x 40 svg: a white rect masked by the mask `id`, whose white part
/// is the left half (`x` 0) or the right half (`x` 20).
const MASKED: &str = r##"<svg width="40" height="40" viewBox="0 0 40 40" style="display: block"><mask id={"m-" + item.k}><rect x={item.x} y="0" width="20" height="40" fill="#fff"/></mask><rect width="40" height="40" fill="#fff" mask={"url(#m-" + item.k + ")"}/></svg>"##;

#[test]
fn a_repeat_of_svgs_with_bound_ids_masks_each_with_its_own_mask() {
    let markup = format!("<repeat each={{marks}}>{MASKED}</repeat>");
    let rows = vec![Row::new("a").with("k", "a").with("x", 0), Row::new("b").with("k", "b").with("x", 20), Row::new("c").with("k", "c").with("x", 0)];
    let mut ui = page(&markup, |ui| ui.set_list("marks", rows), 40.0, 120.0);
    // (each mark: white in the half its mask shows, the page's blue in the other)
    for (top, left) in [(0, true), (40, false), (80, true)] {
        let (l, r) = (pixel(&mut ui, 40.0, 120.0, 10, top + 20), pixel(&mut ui, 40.0, 120.0, 30, top + 20));
        let (white, blue) = if left { (l, r) } else { (r, l) };
        assert_eq!((white, blue), (0xffffff, 0x0000ff), "the mark at y {top}");
    }
}

#[test]
fn a_bound_id_that_changes_makes_the_picture_again() {
    let markup = r##"<svg width="40" height="40" viewBox="0 0 40 40" style="display: block"><mask id={mid}><rect width="20" height="40" fill="#fff"/></mask><rect width="40" height="40" fill="#fff" mask="url(#cut)"/></svg>"##;
    let mut ui = page(markup, |ui| ui.set_data("mid", "cut"), 40.0, 40.0);
    assert_eq!(pixel(&mut ui, 40.0, 40.0, 30, 20), 0x0000ff, "the mask cuts the right half");
    // (a mask that names nothing: the rect is drawn whole, as in Chromium)
    ui.set_data("mid", "other");
    ui.update(40.0, 40.0);
    assert_eq!(pixel(&mut ui, 40.0, 40.0, 30, 20), 0xffffff, "no mask with that id");
    ui.set_data("mid", "cut");
    ui.update(40.0, 40.0);
    assert_eq!(pixel(&mut ui, 40.0, 40.0, 30, 20), 0x0000ff, "the mask is found again");
    assert_eq!(pixel(&mut ui, 40.0, 40.0, 10, 20), 0xffffff);
}

#[test]
fn bound_ids_reach_clip_paths_gradients_and_use() {
    // a clip path (left half), a gradient that is all red, and a symbol
    // drawn by `use`: ids and references all written by expressions
    let markup = r##"<svg width="120" height="40" viewBox="0 0 120 40" style="display: block">
        <defs>
          <clipPath id={"c-" + k}><rect width="20" height="40"/></clipPath>
          <linearGradient id={"g-" + k}><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#f00"/></linearGradient>
          <symbol id={"s-" + k} viewBox="0 0 40 40"><rect width="40" height="40" fill="#0f0"/></symbol>
        </defs>
        <rect width="40" height="40" fill="#fff" clip-path={"url(#c-" + k + ")"}/>
        <rect x="40" width="40" height="40" fill={"url(#g-" + k + ")"}/>
        <use href={"#s-" + k} x="80" width="40" height="40"/>
      </svg>"##;
    let mut ui = page(markup, |ui| ui.set_data("k", "one"), 120.0, 40.0);
    let at = |ui: &mut Ui, x| pixel(ui, 120.0, 40.0, x, 20);
    assert_eq!(at(&mut ui, 10), 0xffffff, "inside the clip");
    assert_eq!(at(&mut ui, 30), 0x0000ff, "clipped away");
    assert_eq!(at(&mut ui, 60), 0xff0000, "the gradient");
    assert_eq!(at(&mut ui, 100), 0x00ff00, "the symbol");
    // (a new key: the ids and the references change together)
    ui.set_data("k", "two");
    ui.update(120.0, 40.0);
    assert_eq!((at(&mut ui, 10), at(&mut ui, 30), at(&mut ui, 60), at(&mut ui, 100)), (0xffffff, 0x0000ff, 0xff0000, 0x00ff00));
}

/// Gaps 170 and 171: every attribute of an inline svg can be bound, also
/// the svg's own `viewBox` and `preserveAspectRatio`, a path's `d`, the
/// geometry of the shapes and a `transform`; a new value draws anew.
#[test]
fn bound_geometry_and_view_box_draw_and_change() {
    let markup = r##"<svg width="120" height="40" viewBox={vb} preserveAspectRatio={par} style="display: block">
        <path d={d} fill="#fff"/>
        <circle cx={cx} cy="2" r={r} fill="#f00"/>
        <polygon points={pts} fill="#0f0"/>
        <rect x="9" y="0" width="1" height="1" fill="#ff0" transform={tf}/>
      </svg>"##;
    let set = |ui: &mut Ui, vb: &str, d: &str, cx: i64| {
        ui.set_data("vb", vb);
        ui.set_data("par", "none");
        ui.set_data("d", d);
        ui.set_data("cx", cx);
        ui.set_data("r", 1);
        ui.set_data("pts", "6 0 8 0 8 4");
        ui.set_data("tf", "translate(2 3)");
    };
    // (the viewBox 12 x 4 on 120 x 40: 10 px a unit)
    let mut ui = page(markup, |ui| set(ui, "0 0 12 4", "M0 0h2v4h-2z", 4), 120.0, 40.0);
    let at = |ui: &mut Ui, x, y| pixel(ui, 120.0, 40.0, x, y);
    assert_eq!(at(&mut ui, 10, 20), 0xffffff, "the path");
    assert_eq!(at(&mut ui, 40, 20), 0xff0000, "the circle");
    assert_eq!(at(&mut ui, 75, 5), 0x00ff00, "the polygon");
    assert_eq!(at(&mut ui, 115, 35), 0xffff00, "the moved rect");
    assert_eq!(at(&mut ui, 25, 20), 0x0000ff, "nothing between");
    // (a new path, circle place and viewBox: 20 px a unit)
    set(&mut ui, "0 0 6 2", "M2 0h1v2h-1z", 1);
    ui.update(120.0, 40.0);
    assert_eq!(at(&mut ui, 50, 30), 0xffffff, "the new path");
    assert_eq!(at(&mut ui, 20, 30), 0xff0000, "the circle in its new place");
    assert_eq!(at(&mut ui, 110, 30), 0x0000ff, "the old path is gone");
}
