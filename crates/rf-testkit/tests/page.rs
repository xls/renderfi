//! A page taller than the window scrolls as in a browser: the root is the
//! viewport (docs/guide/scrolling.md, "The page scrolls").

use rf_testkit::{TestApp, css};

/// html and body as high as the window, a sticky bar, 2000 px of page, a
/// card after it and a fixed node: the probe of a React port.
const PAGE: &str = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><head><style>
html, body { margin: 0; height: 100%; background: #000; color: #fff; }
.bar { position: sticky; top: 0; height: 52px; background: #333; }
.tall { height: 2000px; }
.card { height: 40px; }
.pin { position: fixed; bottom: 0; left: 0; width: 100px; height: 30px; }
</style></head>
<body>
  <div class="bar">a sticky bar</div>
  <div class="tall">2000 px of page</div>
  <div class="card" on-click="card">a card</div>
  <div class="pin">fixed</div>
</body></html>"#;

#[test]
fn the_wheel_scrolls_the_page_to_a_card_below_the_window() {
    let mut app = TestApp::markup(PAGE, (412.0, 839.0));
    let root = app.ui.context().root().unwrap();
    app.expect(css(".card")).hidden();
    app.wheel(css(".bar"), 0.0, 500.0);
    app.advance(1.0);
    assert_eq!(app.ui.scroll_offset(root), (0.0, 500.0));
    assert_eq!(app.rect(&css(".bar")).y, 0.0, "the sticky bar stays at the top");
    assert_eq!(app.rect(&css(".pin")).y, 809.0, "the fixed node stays at the bottom");
    app.wheel(css(".bar"), 0.0, 1000.0);
    app.advance(1.0);
    app.expect(css(".card")).visible();
    assert_eq!(app.rect(&css(".card")).y, 2052.0 - 1253.0);
    assert!(app.click(css(".card")).has("card"));
}

#[test]
fn a_click_scrolls_the_page_to_the_card() {
    let mut app = TestApp::markup(PAGE, (412.0, 839.0));
    assert!(app.click(css(".card")).has("card"), "the driver scrolls the page like any scroll container");
    app.expect(css(".card")).visible();
}
