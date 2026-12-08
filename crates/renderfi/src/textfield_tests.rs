//! The line of an `input` sits in the middle of its content box, as in
//! browsers, whatever the font, `font-size`, `line-height`, padding and
//! height. A box lower than the line cuts the line at the top and the
//! bottom alike (at the padding box), never only at the bottom.

use crate::Ui;

/// A black page with one input (white text, a black border), styled by `css`.
fn page(css: &str, font: Option<&str>) -> Ui {
    let mut ui = Ui::with_threads(1);
    if let Some(name) = font {
        let path = format!("{}/../rf-text/tests/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
        let fonts = ui.fonts_mut();
        let f = fonts.add(crate::Font::from_bytes(std::fs::read(path).unwrap()).unwrap());
        let mut chain = vec![f];
        chain.extend_from_slice(fonts.fallbacks());
        fonts.set_fallbacks(chain);
    }
    ui.set_stylesheet("t", &format!("#f {{ width: 160; border-width: 1; border-color: #000000; color: #ffffff; {css} }}")).unwrap();
    let root = ui.load_markup(r#"<box style="width: 200; height: 120; padding: 10; background-color: #000000; align-items: flex-start"><input id="f" text="ÉHg|"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 120.0);
    ui
}

/// The rows (from the top of the picture) with ink between x0 and x1.
fn ink_rows(s: &crate::Surface, x0: u32, x1: u32) -> Vec<u32> {
    (0..s.height()).filter(|&y| (x0..x1).any(|x| (s.pixel(x, y) >> 8) & 0xFF > 60)).collect()
}

#[test]
fn the_line_of_an_input_is_in_the_middle_and_cut_on_both_sides() {
    let mut cases = 0;
    for font in [None, Some("NotoSansArabicUI-subset.ttf")] {
        for family in ["sans", "mono"] {
            for size in [10.0f32, 13.0, 16.0, 24.0] {
                for line in ["normal", "1", "1.6"] {
                    for pad in [0.0f32, 2.0, 6.0] {
                        for height in [None, Some(12.0f32), Some(22.0), Some(40.0)] {
                            let h = height.map_or(String::new(), |h| format!("height: {h};"));
                            let css = format!("font-family: {family}; font-size: {size}; line-height: {line}; padding: {pad} 4; {h}");
                            let mut ui = page(&css, font);
                            let id = ui.find("f").unwrap();
                            let l = ui.layout(id).unwrap().clone();
                            let lh = l.field.as_ref().unwrap().height;
                            let what = format!("{font:?} {css}: box {:?}, line {:?} ({lh} high)", l.rect, l.content);
                            // the padding box, above and below
                            let (top, bottom) = (l.rect.y + 1.0, l.rect.y + l.rect.height - 1.0);
                            let (line_top, line_bottom) = (l.content.y, l.content.y + l.content.height);
                            // the line box is the line, or what is left of the content box
                            assert!(l.content.height >= lh - 0.01, "{what}");
                            assert!(((line_top - top) - (bottom - line_bottom)).abs() <= 1.01, "the line is in the middle: {what}");
                            if height.is_none() {
                                assert!((l.content.height - lh).abs() < 1.0 && (line_top - top - pad).abs() < 0.01, "a box as high as its line (rounded up): {what}");
                            }
                            // the ink stays in the padding box
                            let s = ui.render(200, 120, 1.0);
                            let rows = ink_rows(&s, l.content.x as u32, (l.content.x + l.content.width) as u32);
                            assert!(!rows.is_empty(), "{what}");
                            let (first, last) = (rows[0] as f32, *rows.last().unwrap() as f32 + 1.0);
                            assert!(first >= top.floor() && last <= bottom.ceil(), "ink {first}..{last} out of the padding box: {what}");
                            if lh.max(1.4 * size) + 2.0 <= bottom - top {
                                // a line that fits is not cut (with `line-height: 1`
                                // the letters stand out of the line: the room is for them)
                                assert!(first > top.floor() && last < bottom.ceil(), "a line that fits is cut ({first}..{last}): {what}");
                            } else if lh - (bottom - top) >= 0.5 * size {
                                // a line much higher than the box (by more than the
                                // room above the accent) is cut at the top and the bottom.
                                // (The empty row between the accent of "É" and the letter
                                // can be the first row in the box: the accent is cut away.)
                                assert!(first <= top.ceil() + 1.0 && last >= bottom.floor(), "cut on one side only ({first}..{last}): {what}");
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 2 * 4 * 3 * 3 * 4);
}

/// A click in the middle of a low input puts the caret in its text, and
/// the caret is drawn in the line.
#[test]
fn a_low_input_takes_clicks_on_its_line() {
    let mut ui = page("font-size: 16; padding: 0 4; height: 12", None);
    let id = ui.find("f").unwrap();
    let r = ui.layout(id).unwrap().rect;
    ui.input(crate::Input::PointerDown { x: r.x + r.width - 2.0, y: r.y + r.height / 2.0, button: crate::PointerButton::Primary, mods: Default::default() });
    ui.input(crate::Input::PointerUp { x: r.x + r.width - 2.0, y: r.y + r.height / 2.0, button: crate::PointerButton::Primary });
    assert_eq!(ui.selection(), Some((id, 5, 5)), "the click is after the text");
}
