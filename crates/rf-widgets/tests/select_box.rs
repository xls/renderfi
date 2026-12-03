//! The box of a `<select>` on a page of the HTML preset, as Chromium
//! draws it: its height follows its line, padding and border (gap 363).

use rf_testkit::TestApp;
use rf_widgets::Widgets;

fn page(body: &str) -> TestApp<Widgets> {
    TestApp::markup(&format!(r#"<link rel="preset" href="html"><body style="margin: 0; font-family: sans-serif">{body}</body>"#), (420.0, 300.0))
}

fn rect(t: &TestApp<Widgets>, id: &str) -> renderfi::Rect {
    t.ui.layout(t.ui.find(id).unwrap()).unwrap().rect
}

/// A select with padding and a font of the page is as tall as an input
/// with the same rule: the line, the padding and the border (Chromium:
/// 43 for both, with Arial). The preset sets `--rf-select-height: auto`; in an
/// app the skin's fixed height stays.
#[test]
fn a_select_is_as_tall_as_its_line_and_padding() {
    let t = page(
        r#"<style>
  .f { display: block; width: 200px; margin: 8px; padding: 12px; font-size: 15px; border: 0.5px solid #999; border-radius: 4px; background: #222; color: white; appearance: none; -webkit-appearance: none; box-sizing: border-box }
  .auto { height: auto }
  .h { height: 30px }
</style>
<select id="a" class="f"><option>NSW</option></select>
<input id="b" class="f" value="Killara"/>
<select id="c" class="f auto"><option>NSW</option></select>
<select id="d" class="f h"><option>NSW</option></select>
<select id="plain"><option>NSW</option></select>"#,
    );
    let (a, b, c) = (rect(&t, "a"), rect(&t, "b"), rect(&t, "c"));
    let text = t.ui.layout(t.ui.context().node(t.ui.find("a").unwrap()).unwrap().children[0]).unwrap().rect;
    // the line of the text, 12 px of padding and a 0.5 px border on each side
    assert!((a.height - (text.height + 24.0 + 1.0)).abs() < 1.01, "{a:?} {text:?}");
    assert!((a.height - b.height).abs() < 1.01, "{a:?} {b:?}");
    assert_eq!(a.height, c.height);
    assert_eq!(a.width, 200.0);
    // a height of the page wins
    assert_eq!(rect(&t, "d").height, 30.0);
    // with no padding: the line and the border
    let plain = rect(&t, "plain");
    let line = t.ui.layout(t.ui.context().node(t.ui.find("plain").unwrap()).unwrap().children[0]).unwrap().rect.height;
    assert_eq!(plain.height, line + 2.0);
}

/// In an app (no HTML preset) the skin's height stays, and a smaller
/// height of the app wins over it.
#[test]
fn in_an_app_the_skins_height_stays() {
    let t = TestApp::markup(
        r#"<box style="flex-direction: column; align-items: flex-start; gap: 4">
  <select id="a"><option>One</option></select>
  <select id="b" style="height: 18"><option>One</option></select>
  <select id="c" style="font-size: 10"><option>One</option></select>
</box>"#,
        (420.0, 300.0),
    );
    assert_eq!([rect(&t, "a").height, rect(&t, "b").height, rect(&t, "c").height], [22.0, 18.0, 22.0]);
}
