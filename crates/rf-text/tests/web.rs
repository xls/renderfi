//! The layout options behind the web's text properties: text-indent,
//! word-break, overflow-wrap, break-spaces, raised spans, tabular digits
//! and the ellipsis.

mod common;
use common::*;
use rf_text::*;

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    fc.add(regular());
    fc.add(mono());
    fc
}

fn style() -> TextStyle {
    TextStyle { size: 20.0, ..TextStyle::default() }
}

fn lay(fc: &FontCollection, text: &str, options: LayoutOptions) -> TextLayout {
    layout(fc, &[Span { text, style: style() }], &options)
}

fn lines<'a>(text: &'a str, l: &TextLayout) -> Vec<&'a str> {
    l.lines.iter().map(|ln| &text[ln.start..ln.end]).collect()
}

#[test]
fn the_first_line_is_indented() {
    let fc = coll();
    let text = "one two three four five six";
    let plain = lay(&fc, text, LayoutOptions { max_width: Some(120.0), ..Default::default() });
    let l = lay(&fc, text, LayoutOptions { max_width: Some(120.0), indent: 60.0, ..Default::default() });
    assert_eq!(l.glyphs[0].x, 60.0);
    assert_eq!(l.glyphs[l.lines[1].glyph_start].x, 0.0);
    assert!(l.lines[0].end <= plain.lines[0].end, "no more fits on the first line");
    assert!(l.lines[0].width <= 120.0 + 1e-3, "{}", l.lines[0].width);
    // a new paragraph is not indented again
    let l = lay(&fc, "a\nb", LayoutOptions { indent: 10.0, ..Default::default() });
    assert_eq!((l.glyphs[0].x, l.glyphs[l.lines[1].glyph_start].x), (10.0, 0.0));
    // the caret and hit tests follow the glyphs
    assert_eq!(l.caret(0).0, 10.0);
    assert_eq!(l.hit_test(11.0, 5.0), 0);
}

#[test]
fn word_break_and_overflow_wrap() {
    let fc = coll();
    let text = "aaaa bbbbbbbbbbbbbbbb cc";
    let w = Some(100.0);
    let normal = lay(&fc, text, LayoutOptions { max_width: w, ..Default::default() });
    assert_eq!(lines(text, &normal)[0], "aaaa ");
    assert!(normal.lines.len() >= 3, "the long word is cut");
    assert!(normal.lines.iter().all(|l| l.width <= 100.0 + 1e-3));
    let keep = lay(&fc, text, LayoutOptions { max_width: w, keep_words: true, ..Default::default() });
    assert_eq!(lines(text, &keep), ["aaaa ", "bbbbbbbbbbbbbbbb ", "cc"]);
    assert!(keep.lines[1].width > 100.0, "the word sticks out");
    let all = lay(&fc, text, LayoutOptions { max_width: w, word_break: WordBreak::BreakAll, ..Default::default() });
    assert!(lines(text, &all)[0].len() > 5, "the first line is filled: {:?}", lines(text, &all));
    assert!(all.lines.iter().all(|l| l.width <= 100.0 + 1e-3));
    // keep-all: no break between CJK characters (the emergency break still cuts)
    let cjk = "\u{4e00}\u{4e8c}\u{4e09} \u{56db}\u{4e94}\u{516d}";
    let broken = lay(&fc, cjk, LayoutOptions { max_width: Some(70.0), keep_words: true, ..Default::default() });
    let kept = lay(&fc, cjk, LayoutOptions { max_width: Some(70.0), keep_words: true, word_break: WordBreak::KeepAll, ..Default::default() });
    assert!(broken.lines.len() >= kept.lines.len());
    assert_eq!(lines(cjk, &kept).len(), 2, "{:?}", lines(cjk, &kept));
}

#[test]
fn break_spaces_wraps_spaces() {
    let fc = coll();
    let text = "ab                    cd";
    let hang = lay(&fc, text, LayoutOptions { max_width: Some(60.0), ..Default::default() });
    let wrap = lay(&fc, text, LayoutOptions { max_width: Some(60.0), break_spaces: true, ..Default::default() });
    assert_eq!(hang.lines.len(), 2, "spaces hang out of the line");
    assert!(wrap.lines.len() > 2, "spaces take room and wrap: {}", wrap.lines.len());
    // nothing is lost: the lines cover the text
    assert_eq!(wrap.lines.last().unwrap().end, text.len());
}

#[test]
fn a_raised_span_and_tabular_digits() {
    let fc = coll();
    let up = TextStyle { rise: 6.0, ..style() };
    let l = layout(&fc, &[Span { text: "x", style: style() }, Span { text: "2", style: up }], &LayoutOptions::default());
    assert_eq!(l.glyphs[0].y - l.glyphs[1].y, 6.0);
    let flat = lay(&fc, "x2", LayoutOptions::default());
    assert_eq!(l.height, flat.height + 6.0, "the line makes room above");
    assert_eq!(l.lines[0].baseline, flat.lines[0].baseline + 6.0);
    let down = TextStyle { rise: -4.0, ..style() };
    let l = layout(&fc, &[Span { text: "x", style: style() }, Span { text: "2", style: down }], &LayoutOptions::default());
    assert_eq!(l.glyphs[1].y - l.glyphs[0].y, 4.0);
    // tabular: every digit as wide as the widest
    let tab = TextStyle { tabular: true, ..style() };
    let w = |text: &str, st: TextStyle| layout(&fc, &[Span { text, style: st }], &LayoutOptions::default()).width;
    let widest = ('0'..='9').map(|d| w(&d.to_string(), style())).fold(0.0, f32::max);
    for d in '0'..='9' {
        assert!((w(&d.to_string(), tab) - widest).abs() < 1e-3, "{d}");
    }
    assert_eq!(w("abc", tab), w("abc", style()), "letters are as they were");
}

#[test]
fn ellipsis_cuts_one_line() {
    let fc = coll();
    let text = "a long line of text that does not fit";
    let l = lay(&fc, text, LayoutOptions::default());
    assert!(l.ellipsize(&fc, l.width + 1.0).is_none(), "it fits");
    let cut = l.ellipsize(&fc, 100.0).unwrap();
    assert!(cut.width <= 100.0 + 1e-3 && cut.width > 70.0, "{}", cut.width);
    let n = cut.glyphs.len();
    assert_eq!(&cut.glyphs[..n - 2], &l.glyphs[..n - 2]);
    let dots = fc.get(FontId(0)).unwrap().glyph_id('\u{2026}').unwrap();
    assert_eq!(cut.glyphs[n - 2].glyph, dots);
    assert_eq!(cut.glyphs[n - 2].cluster, n - 2, "the dots stand for the first hidden character");
    assert_eq!((cut.lines.len(), cut.lines[0].glyph_end, cut.text_len, cut.height), (1, n, text.len(), l.height));
    // the end mark follows the dots
    assert!((cut.glyphs[n - 1].x - cut.width).abs() < 1e-3);
    // too narrow for anything: only the dots
    let tiny = l.ellipsize(&fc, 1.0).unwrap();
    assert_eq!(tiny.glyphs.len(), 2);
    // more than one line, or right-to-left text, is left alone
    let two = lay(&fc, "a\nb", LayoutOptions::default());
    assert!(two.ellipsize(&fc, 1.0).is_none());
    let rtl = lay(&fc, "\u{5d0}\u{5d1}\u{5d2}\u{5d3}\u{5d4}", LayoutOptions::default());
    assert!(rtl.ellipsize(&fc, 1.0).is_none());
}
