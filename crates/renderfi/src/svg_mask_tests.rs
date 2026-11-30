//! SVG `mask` in an inline svg of an HTML page: a luminance mask cuts a
//! hole, a mask works with transforms and together with clip paths.

use crate::Ui;

/// Four pictures of 80 x 80, 10 px apart, on a gray page (#444): each
/// one in Chromium is noted at its `<svg>`.
const PAGE: &str = r##"<!DOCTYPE html><link rel="preset" href="html">
<body style="margin: 0; background: #444; padding: 10px; display: flex; gap: 10px">
  <!-- 1: a white circle with a hole cut by a mask: a white ring -->
  <svg viewBox="0 0 100 100" style="width: 80px; height: 80px"><defs><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><circle cx="50" cy="50" r="20" fill="#000"/></mask></defs><g mask="url(#m)"><circle cx="50" cy="50" r="40" fill="#fff"/></g></svg>
  <!-- 2: the same, the pupil a unit circle placed by transforms -->
  <svg viewBox="0 0 100 100" style="width: 80px; height: 80px"><defs><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><g fill="#000" transform="translate(50 50) rotate(0) scale(20)"><circle r="1" transform="translate(0 0) scale(1)"/></g></mask></defs><g mask="url(#m)"><circle r="1" fill="#fff" transform="translate(50 50) scale(40)"/></g></svg>
  <!-- 3: a black pupil clipped by two nested clip paths: a black disc on red -->
  <svg viewBox="0 0 100 100" style="width: 80px; height: 80px"><defs><clipPath id="a"><rect x="-0.5" y="-0.5" width="1" height="1" transform="translate(50 50) rotate(0) scale(90 90)"/></clipPath><clipPath id="b"><circle r="1" transform="translate(50 50) scale(40)"/></clipPath></defs><rect width="100" height="100" fill="red"/><g clip-path="url(#a)"><g clip-path="url(#b)"><g fill="#000" transform="translate(50 50) scale(20)"><circle r="1"/></g></g></g></svg>
  <!-- 4: a mask and a clip path on one group: a white ring on red -->
  <svg viewBox="0 0 100 100" style="width: 80px; height: 80px"><defs><clipPath id="a"><rect x="-0.5" y="-0.5" width="1" height="1" transform="translate(50 50) scale(90 90)"/></clipPath><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><circle cx="50" cy="50" r="20" fill="#000"/></mask></defs><rect width="100" height="100" fill="red"/><g clip-path="url(#a)" mask="url(#m)"><circle cx="50" cy="50" r="40" fill="#fff"/></g></svg>
</body>"##;

const GRAY: u32 = 0xff44_4444;
const WHITE: u32 = 0xffff_ffff;
const BLACK: u32 = 0xff00_0000;
const RED: u32 = 0xffff_0000;

#[test]
fn the_probe_draws_rings_and_discs_as_chromium() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    assert!(ui.take_warnings().is_empty());
    let s = ui.render(380, 100, 1.0);
    // picture k is at x = 10 + 90 k, y = 10; its centre is 40 px in. One
    // unit of the viewBox is 0.8 px: the ring is 16 to 32 px from the centre.
    let at = |k: i32, dx: i32, dy: i32| s.pixel((50 + 90 * k + dx) as u32, (50 + dy) as u32);
    for k in [0, 1] {
        assert_eq!(at(k, 0, 0), GRAY, "picture {}: the hole shows the page", k + 1);
        assert_eq!(at(k, 8, 0), GRAY, "picture {}: the hole", k + 1);
        assert_eq!(at(k, 24, 0), WHITE, "picture {}: the ring", k + 1);
        assert_eq!(at(k, 0, -24), WHITE, "picture {}: the ring", k + 1);
        assert_eq!(at(k, 36, 0), GRAY, "picture {}: outside the ring", k + 1);
    }
    // 3: a black disc of radius 16 px on red
    assert_eq!(at(2, 0, 0), BLACK);
    assert_eq!(at(2, 12, 0), BLACK);
    assert_eq!(at(2, 24, 0), RED);
    assert_eq!(at(2, 37, 37), RED);
    // 4: a white ring on red
    assert_eq!(at(3, 0, 0), RED, "the hole shows the red rect");
    assert_eq!(at(3, 8, 0), RED);
    assert_eq!(at(3, 24, 0), WHITE, "the ring");
    assert_eq!(at(3, 0, 24), WHITE, "the ring");
    assert_eq!(at(3, 36, 0), RED);
}

#[test]
fn mask_type_alpha_reads_the_alpha_only() {
    // a black rect: its luminance is 0 (hides), its alpha is 1 (shows)
    let svg = |ty: &str| {
        format!(
            r##"<svg viewBox="0 0 10 10" style="width: 10px; height: 10px"><mask id="m" {ty} maskUnits="userSpaceOnUse" x="0" y="0" width="10" height="10"><rect width="10" height="10" fill="#000"/></mask><rect width="10" height="10" fill="#fff" mask="url(#m)"/></svg>"##
        )
    };
    let page = format!(r#"<!DOCTYPE html><link rel="preset" href="html"><body style="margin: 0; background: #444; display: flex">{}{}{}</body>"#, svg(""), svg(r#"mask-type="alpha""#), svg(r#"style="mask-type: alpha""#));
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(&page).unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(30, 10, 1.0);
    assert_eq!(s.pixel(5, 5), GRAY, "luminance: black hides");
    assert_eq!(s.pixel(15, 5), WHITE, "alpha: an opaque black shows");
    assert_eq!(s.pixel(25, 5), WHITE, "mask-type in CSS");
}
