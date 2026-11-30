//! Spans with a background, a border, padding and margins: room in the
//! line, boxes behind the text, and `box-decoration-break` across lines.

use crate::*;
use rf_render::{Cmd, Fill};

fn page(css: &str, markup: &str, width: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(width, 300.0);
    ui
}

/// The rects of one color in the display list.
fn rects_of(ui: &mut Ui, color: u32) -> Vec<(f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for c in &ui.display_list().flatten().cmds {
        if let Cmd::Rect { rect, fill: Fill::Solid(c), .. } = c
            && *c == color
        {
            out.push((rect.x, rect.y, rect.width, rect.height));
        }
    }
    out
}

const RED: u32 = 0xFFFF_0000;

/// A span's margin, border and padding make room at its ends in the
/// line; its background covers its letters and its padding.
#[test]
fn a_span_with_padding_makes_room_and_draws_its_box() {
    let css = "text { font-size: 16; white-space: nowrap } .p { padding: 2px 8px; margin: 0 4px; background-color: #ff0000 }";
    let mut ui = page(css, r#"<box style="flex-direction: column; align-items: flex-start"><text id="a">x <span>word</span> y</text><text id="b">x <span class="p">word</span> y</text></box>"#, 400.0);
    let w = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect.width;
    // (widths keep their fractions: the difference is a hair off)
    assert!((w(&ui, "b") - w(&ui, "a") - 24.0).abs() < 1e-3, "8 + 8 of padding and 4 + 4 of margin");
    let bg = rects_of(&mut ui, RED);
    assert_eq!(bg.len(), 1, "{bg:?}");
    let b = ui.layout(ui.find("b").unwrap()).unwrap().rect;
    let r = bg[0];
    // the box starts after the left margin, and is taller than the letters by the padding
    assert!(r.0 > b.x + 4.0 && r.2 > 16.0 + 30.0 && r.3 > 16.0, "{r:?}");
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// A span broken across lines: with `slice` its first piece has the start
/// padding and the last the end padding; with `clone` both have both.
#[test]
fn box_decoration_break_slice_and_clone() {
    let css = "text { font-size: 16; width: 120 } .s { padding: 0 10px; background-color: #ff0000 } .c { box-decoration-break: clone }";
    let words = "aaa bbb ccc ddd eee fff ggg hhh";
    let mut slice = page(css, &format!(r#"<box><text>x <span class="s">{words}</span></text></box>"#), 400.0);
    let mut clone = page(css, &format!(r#"<box><text>x <span class="s c">{words}</span></text></box>"#), 400.0);
    let (s, c) = (rects_of(&mut slice, RED), rects_of(&mut clone, RED));
    assert!(s.len() >= 2 && s.len() == c.len(), "{s:?} {c:?}");
    // the second piece starts at the line start without padding (slice)
    // and 10 px before its letters (clone)
    let (s1, c1) = (s[1], c[1]);
    assert!((s1.0 - c1.0 - 10.0).abs() < 0.01, "{s1:?} {c1:?}");
    // the first piece of slice has no end padding: it ends at its letters
    assert!(c[0].2 - s[0].2 > 9.0, "{:?} {:?}", s[0], c[0]);
}

/// A span with a border draws it around each piece: top and bottom on
/// every piece, the sides at the ends of the span.
#[test]
fn a_span_border_is_drawn_on_its_pieces() {
    let css = "text { font-size: 16; width: 120 } .s { border: 2px solid #ff0000 }";
    let mut ui = page(css, r#"<box><text>x <span class="s">aaa bbb ccc ddd eee fff ggg</span></text></box>"#, 400.0);
    let sides = rects_of(&mut ui, RED);
    let horizontal = sides.iter().filter(|r| r.3 == 2.0).count();
    let vertical = sides.iter().filter(|r| r.2 == 2.0 && r.3 > 2.0).count();
    assert!(horizontal >= 4 && vertical == 2, "{sides:?}");
}

/// `mark` of the HTML preset has its yellow background, as in a browser.
#[cfg(feature = "html-preset")]
#[test]
fn mark_has_its_background() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui.load_markup("<p>a <mark>marked</mark> word</p>").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rects_of(&mut ui, 0xFFFF_FF00).len(), 1);
}
