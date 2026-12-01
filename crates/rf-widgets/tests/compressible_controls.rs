//! Form controls with a percentage width are compressible, as in
//! Chromium (CSS Sizing 3, 5.2.2; gap 364): a `width: 100%` select, input
//! or textarea adds only its padding and border to the min-content width
//! of the box around it, so `1fr` grid cells stay equal however long the
//! select's options are. A select with no percentage width is still as
//! wide as its longest option.

use rf_testkit::TestApp;
use rf_widgets::Widgets;

fn page(body: &str) -> TestApp<Widgets> {
    let css = ".pair { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; width: 380px; margin: 8px }
               .f { padding: 12px; font-size: 15px; border: 0.5px solid #999; box-sizing: border-box }";
    TestApp::markup(&format!(r#"<link rel="preset" href="html"><body style="margin: 0; font-family: sans-serif"><style>{css}</style>{body}</body>"#), (420.0, 300.0))
}

fn width(t: &TestApp<Widgets>, id: &str) -> f32 {
    t.ui.layout(t.ui.find(id).unwrap()).unwrap().rect.width
}

const LONG: &str = r#"<option>New South Wales</option><option>Australian Capital Territory</option>"#;

#[test]
fn percentage_wide_controls_leave_fr_cells_equal() {
    for (style, what) in [("width: 100%", "width"), ("width: calc(100% - 2px)", "calc"), ("width: 100%; max-width: 100%", "max-width too")] {
        let t = page(&format!(
            r#"<div class="pair"><div id="c"><select class="f" style="{style}">{LONG}</select></div><div id="d"><input class="f" style="{style}" value="2071"></div></div>
<div class="pair"><div id="e"><textarea class="f" style="{style}" cols="80"></textarea></div><div id="g"><input class="f" style="{style}"></div></div>"#
        ));
        for id in ["c", "d", "e", "g"] {
            assert_eq!(width(&t, id), 184.0, "#{id} with {what}");
        }
    }
}

#[test]
fn a_select_without_a_percentage_keeps_its_longest_option() {
    let t = page(&format!(r#"<div class="pair"><div id="c"><select id="s" class="f">{LONG}</select></div><div id="d"><input class="f" style="width: 100%"></div></div>"#));
    assert!(width(&t, "c") > 184.0, "{}", width(&t, "c"));
    assert_eq!(width(&t, "c"), width(&t, "s"));
}
