mod common;
use common::*;
use rf_text::*;

const EPS: f32 = 1e-3;

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    fc.add(regular()); // FontId(0)
    fc.add(mono()); // FontId(1)
    fc.add(bold()); // FontId(2)
    fc
}

fn style(size: f32) -> TextStyle {
    TextStyle { size, ..TextStyle::default() }
}

fn lay(fc: &FontCollection, text: &str, max_width: Option<f32>, align: TextAlign) -> TextLayout {
    layout(fc, &[Span { text, style: style(20.0) }], &LayoutOptions { max_width, align, align_width: None, ..Default::default() })
}

/// Pixel width of `s` laid out on one line at size 20 (font 0), excluding trailing spaces.
fn width_of(fc: &FontCollection, s: &str) -> f32 {
    lay(fc, s, None, TextAlign::Start).width
}

fn line_text<'a>(text: &'a str, l: &LineInfo) -> &'a str {
    &text[l.start..l.end]
}

#[test]
fn single_line_positions() {
    let fc = coll();
    let f = fc.get(FontId(0)).unwrap();
    let l = lay(&fc, "Hello", None, TextAlign::Start);
    assert_eq!(l.text_len, 5);
    assert_eq!(l.lines.len(), 1);
    // 5 glyphs + the paragraph terminator.
    assert_eq!(l.glyphs.len(), 6);
    let clusters: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    assert_eq!(clusters, [0, 1, 2, 3, 4, 5]);
    assert_eq!(l.glyphs[0].x, 0.0);
    assert_eq!(l.glyphs[0].glyph, f.glyph_id('H').unwrap());
    let mut expect = 0.0;
    for (i, c) in "Hello".chars().enumerate() {
        assert!((l.glyphs[i].x - expect).abs() < EPS);
        expect += f.advance(f.glyph_id(c).unwrap()) * 20.0 / 1000.0;
    }
    assert!((l.width - expect).abs() < EPS);
    assert!((l.glyphs[5].x - expect).abs() < EPS);
    let line = l.lines[0];
    assert_eq!((line.start, line.end, line.glyph_start, line.glyph_end), (0, 5, 0, 6));
    assert!((line.height - 24.0).abs() < EPS);
    assert!((l.height - 24.0).abs() < EPS);
    for g in &l.glyphs {
        assert_eq!(g.y, line.baseline);
        assert_eq!(g.size, 20.0);
        assert_eq!(g.color, 0xFF00_0000);
        assert_eq!(g.font, FontId(0));
    }
}

#[test]
fn baseline_half_leading() {
    let fc = coll();
    let l = lay(&fc, "x", None, TextAlign::Start);
    // ascent 1.069em, descent 0.293em, line-height 1.2em. As in Blink the
    // ascent and the descent are whole pixels (21 and 6) and the leading
    // above is half of the rest, rounded down: floor(-3 / 2) = -2
    let (a, d, lh) = ((1.069f32 * 20.0).round(), (0.293f32 * 20.0).round(), 24.0);
    let above = ((lh - (a + d)) / 2.0).floor();
    assert_eq!(l.lines[0].baseline, above + a);
    assert_eq!(l.lines[0].baseline, 19.0);
}

/// Noto Sans with other vertical metrics: hhea and OS/2 typo ascender,
/// descender and line gap, and the USE_TYPO_METRICS bit.
fn with_metrics(hhea: (i16, i16, i16), typo: (i16, i16, i16), use_typo: bool) -> Font {
    let mut b = font_bytes("NotoSans-Regular.ttf");
    let tables = u16::from_be_bytes([b[4], b[5]]) as usize;
    let offset = |b: &[u8], tag: &[u8; 4]| {
        (0..tables).map(|i| 12 + 16 * i).find(|&r| &b[r..r + 4] == tag).map(|r| u32::from_be_bytes([b[r + 8], b[r + 9], b[r + 10], b[r + 11]]) as usize).unwrap()
    };
    let put = |b: &mut [u8], at: usize, v: i16| b[at..at + 2].copy_from_slice(&v.to_be_bytes());
    let (h, o) = (offset(&b, b"hhea"), offset(&b, b"OS/2"));
    for (i, v) in [hhea.0, hhea.1, hhea.2].into_iter().enumerate() {
        put(&mut b, h + 4 + 2 * i, v);
    }
    for (i, v) in [typo.0, typo.1, typo.2].into_iter().enumerate() {
        put(&mut b, o + 68 + 2 * i, v);
    }
    let sel = u16::from_be_bytes([b[o + 62], b[o + 63]]);
    let sel = if use_typo { sel | 1 << 7 } else { sel & !(1 << 7) };
    b[o + 62..o + 64].copy_from_slice(&sel.to_be_bytes());
    Font::from_bytes(b).unwrap()
}

/// The lines of `text` at `size` px with `line-height: normal`.
fn normal_lines(font: Font, text: &str, size: f32) -> Vec<LineInfo> {
    let mut fc = FontCollection::new();
    fc.add(font);
    let st = TextStyle { size, line_height: 0.0, ..TextStyle::default() };
    layout(&fc, &[Span { text, style: st }], &LayoutOptions::default()).lines
}

#[test]
fn line_height_normal_rounds_like_browsers() {
    // ascender 945, descender -255, no line gap, USE_TYPO_METRICS (a font
    // of a real port). At 13 px: 12.285 + 3.315; Chromium rounds each one:
    // 12 + 3 = 15 px a line, the baseline 12 px below the top.
    let f = || with_metrics((945, -255, 0), (945, -255, 0), true);
    let lines = normal_lines(f(), "ab\ncd", 13.0);
    assert_eq!(lines.len(), 2);
    for (i, l) in lines.iter().enumerate() {
        assert_eq!((l.top, l.height, l.baseline - l.top), (15.0 * i as f32, 15.0, 12.0), "line {i}");
    }
    // at 14 px: 13.23 + 3.57 is 13 + 4
    let l = normal_lines(f(), "ab", 14.0)[0];
    assert_eq!((l.height, l.baseline), (17.0, 13.0));
    // without USE_TYPO_METRICS the hhea values count: 1100 and -300 at 13
    // px are 14.3 + 3.9, 14 + 4
    let l = normal_lines(with_metrics((1100, -300, 0), (945, -255, 0), false), "ab", 13.0)[0];
    assert_eq!((l.height, l.baseline), (18.0, 14.0));
    // a line gap is rounded too: 945, -255 and 200 at 13 px are
    // 12 + 3 + 3 (2.6); as in Blink the part above is half of it rounded
    // down (1), the rest goes below
    let l = normal_lines(with_metrics((945, -255, 200), (945, -255, 200), true), "ab", 13.0)[0];
    assert_eq!((l.height, l.baseline), (18.0, 13.0));
    // a number keeps its exact height
    let mut fc = FontCollection::new();
    fc.add(f());
    let st = TextStyle { size: 13.0, line_height: 1.25, ..TextStyle::default() };
    let l = layout(&fc, &[Span { text: "ab", style: st }], &LayoutOptions::default()).lines[0];
    assert!((l.height - 16.25).abs() < EPS);
}

#[test]
fn kerning_applies_between_same_font_and_size() {
    let fc = coll();
    let f = fc.get(FontId(0)).unwrap();
    let a = f.advance(f.glyph_id('A').unwrap()) * 0.02;
    let v = f.advance(f.glyph_id('V').unwrap()) * 0.02;
    let l = lay(&fc, "AV", None, TextAlign::Start);
    assert!((l.glyphs[1].x - (a - 40.0 * 0.02)).abs() < EPS);
    assert!((l.width - (a + v - 0.8)).abs() < EPS);
    let l = lay(&fc, "To", None, TextAlign::Start);
    let t = f.advance(f.glyph_id('T').unwrap()) * 0.02;
    assert!((l.glyphs[1].x - (t - 1.4)).abs() < EPS);
    // Different sizes: no kerning across the span boundary.
    let l = layout(
        &fc,
        &[Span { text: "A", style: style(20.0) }, Span { text: "V", style: style(30.0) }],
        &LayoutOptions::default(),
    );
    assert!((l.glyphs[1].x - a).abs() < EPS);
    // Same style split over two spans: still kerned.
    let l = layout(
        &fc,
        &[Span { text: "A", style: style(20.0) }, Span { text: "V", style: style(20.0) }],
        &LayoutOptions::default(),
    );
    assert!((l.glyphs[1].x - (a - 0.8)).abs() < EPS);
}

#[test]
fn letter_spacing() {
    let fc = coll();
    let st = TextStyle { size: 20.0, letter_spacing: 3.0, ..TextStyle::default() };
    let base = width_of(&fc, "abc");
    let l = layout(&fc, &[Span { text: "abc", style: st }], &LayoutOptions::default());
    assert!((l.width - (base + 9.0)).abs() < EPS);
}

#[test]
fn wrapping_at_spaces_with_hanging_whitespace() {
    let fc = coll();
    let text = "alpha beta beta alpha";
    let w2 = width_of(&fc, "alpha beta");
    let l = lay(&fc, text, Some(w2 + 1.0), TextAlign::Start);
    let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
    assert_eq!(lines, ["alpha beta ", "beta alpha"]);
    // Trailing space hangs: not part of the width.
    assert!((l.lines[0].width - w2).abs() < EPS);
    for ln in &l.lines {
        assert!(ln.width <= w2 + 1.0);
    }
    assert_eq!(l.lines[1].start, l.lines[0].end);
    // Second line starts at x = 0 and sits one line below.
    assert_eq!(l.glyphs[l.lines[1].glyph_start].x, 0.0);
    assert!((l.lines[1].top - 24.0).abs() < EPS);
    assert!((l.height - 48.0).abs() < EPS);
    assert!((l.width - w2).abs() < EPS);

    // Exactly fitting width still fits (no wrap), many trailing spaces never wrap.
    let l = lay(&fc, "alpha beta", Some(w2), TextAlign::Start);
    assert_eq!(l.lines.len(), 1);
    let l = lay(&fc, "alpha beta          ", Some(w2), TextAlign::Start);
    assert_eq!(l.lines.len(), 1);
    assert!((l.lines[0].width - w2).abs() < EPS);
    // No max width: never wraps.
    let l = lay(&fc, &"word ".repeat(200), None, TextAlign::Start);
    assert_eq!(l.lines.len(), 1);
}

#[test]
fn long_word_breaks_at_characters() {
    let fc = coll();
    let w = width_of(&fc, "abc");
    let text = "abcabcabcab";
    let l = lay(&fc, text, Some(w + 0.5), TextAlign::Start);
    let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
    assert_eq!(lines, ["abc", "abc", "abc", "ab"]);
    // Zero width: one unit per line, never an empty line or infinite loop.
    let l = lay(&fc, "abc", Some(0.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 3);
}

#[test]
fn no_break_before_closing_punctuation() {
    let fc = coll();
    let text = "aa bb!";
    let w = width_of(&fc, "aa bb");
    let l = lay(&fc, text, Some(w + 0.1), TextAlign::Start);
    let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
    assert_eq!(lines, ["aa ", "bb!"]);
    let text = "word (aside), more.";
    let w = width_of(&fc, "word (aside)");
    let l = lay(&fc, text, Some(w + 0.1), TextAlign::Start);
    let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
    assert_eq!(lines, ["word ", "(aside), ", "more."]);
}

#[test]
fn break_after_hyphens() {
    let fc = coll();
    for text in ["well-known", "well\u{2010}known"] {
        let w = width_of(&fc, &text[..text.len() - 3]);
        let l = lay(&fc, text, Some(w), TextAlign::Start);
        let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[1], "known");
    }
}

#[test]
fn cjk_breaks_between_ideographs_and_missing_glyphs_use_notdef() {
    let fc = coll();
    let text = "中文字体测试";
    let l = lay(&fc, text, None, TextAlign::Start);
    // Noto Sans has no CJK: notdef of the span font, with a nonzero advance.
    for g in &l.glyphs[..6] {
        assert_eq!(g.glyph, GlyphId(0));
        assert_eq!(g.font, FontId(0));
    }
    let one = l.glyphs[1].x;
    assert!(one > 0.0);
    let l = lay(&fc, text, Some(one * 2.5), TextAlign::Start);
    let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
    assert_eq!(lines, ["中文", "字体", "测试"]);
    // No break before ideographic full stop.
    let text = "中文。字";
    let l = lay(&fc, text, Some(one * 2.5), TextAlign::Start);
    let lines: Vec<&str> = l.lines.iter().map(|ln| line_text(text, ln)).collect();
    assert_eq!(lines, ["中", "文。", "字"]);
}

#[test]
fn fallback_fonts_are_used() {
    let mut fc = coll();
    fc.set_fallbacks(vec![FontId(1)]);
    let l = lay(&fc, "a→b", None, TextAlign::Start);
    assert_eq!(l.glyphs[0].font, FontId(0));
    assert_eq!(l.glyphs[1].font, FontId(1));
    assert_ne!(l.glyphs[1].glyph, GlyphId(0));
    assert_eq!(l.glyphs[2].font, FontId(0));
    // Mono advance 600 units at 20px.
    assert!((l.glyphs[2].x - l.glyphs[1].x - 12.0).abs() < EPS);
}

#[test]
fn hard_breaks_and_empty_lines() {
    let fc = coll();
    let l = lay(&fc, "a\nb", None, TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!((l.lines[0].start, l.lines[0].end), (0, 1));
    assert_eq!((l.lines[1].start, l.lines[1].end), (2, 3));

    let l = lay(&fc, "a\r\nb", None, TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!((l.lines[0].start, l.lines[0].end), (0, 1));
    assert_eq!((l.lines[1].start, l.lines[1].end), (3, 4));

    let l = lay(&fc, "\n\n", None, TextAlign::Start);
    assert_eq!(l.lines.len(), 3);
    for (i, ln) in l.lines.iter().enumerate() {
        assert_eq!((ln.start, ln.end), (i, i));
        assert!((ln.height - 24.0).abs() < EPS);
        assert!((ln.top - 24.0 * i as f32).abs() < EPS);
        assert_eq!(ln.width, 0.0);
    }
    assert!((l.height - 72.0).abs() < EPS);

    // Empty line takes the style at that position.
    let l = layout(
        &fc,
        &[Span { text: "a\n", style: style(20.0) }, Span { text: "\nb", style: style(40.0) }],
        &LayoutOptions::default(),
    );
    assert_eq!(l.lines.len(), 3);
    assert!((l.lines[0].height - 24.0).abs() < EPS);
    assert!((l.lines[1].height - 48.0).abs() < EPS);
    assert!((l.lines[2].height - 48.0).abs() < EPS);
}

#[test]
fn empty_text() {
    let fc = coll();
    let l = lay(&fc, "", None, TextAlign::Start);
    assert_eq!(l.lines.len(), 1);
    assert_eq!(l.text_len, 0);
    assert!((l.lines[0].height - 24.0).abs() < EPS);
    assert_eq!(l.width, 0.0);
    assert_eq!(l.hit_test(100.0, 100.0), 0);
    assert_eq!(l.caret(0), (0.0, 0.0, l.lines[0].height));

    // No spans at all: default style (14px * 1.2).
    let l = layout(&fc, &[], &LayoutOptions::default());
    assert_eq!(l.lines.len(), 1);
    assert!((l.height - 16.8).abs() < EPS);
    // Empty collection never panics.
    let empty = FontCollection::new();
    let l = layout(
        &empty,
        &[Span { text: "hi\nthere", style: style(10.0) }],
        &LayoutOptions { max_width: Some(5.0), align: TextAlign::Center, align_width: None, ..Default::default() },
    );
    assert_eq!(l.lines.len(), 2);
    assert!((l.height - 24.0).abs() < EPS);
}

#[test]
fn rich_spans_mixed_sizes() {
    let fc = coll();
    let spans = [
        Span { text: "small ", style: style(14.0) },
        Span {
            text: "BIG",
            style: TextStyle { size: 28.0, font: FontId(2), color: 0xFFFF_0000, ..TextStyle::default() },
        },
        Span { text: " tail", style: style(14.0) },
    ];
    let l = layout(&fc, &spans, &LayoutOptions::default());
    assert_eq!(l.lines.len(), 1);
    let ln = l.lines[0];
    // Height = max(size * line_height) for a single font family with equal metrics.
    assert!((ln.height - 28.0 * 1.2).abs() < EPS);
    // (whole-pixel ascent and descent, the leading above rounded down, as in Blink)
    let (a, d) = ((1.069f32 * 28.0).round(), (0.293f32 * 28.0).round());
    let above = ((33.6 - (a + d)) / 2.0f32).floor();
    assert!((ln.baseline - (above + a)).abs() < EPS);
    // The small text's own baseline would be higher; everything shares the line baseline.
    for g in &l.glyphs {
        assert_eq!(g.y, ln.baseline);
    }
    let big = l.glyphs.iter().find(|g| g.cluster == 6).unwrap();
    assert_eq!(big.size, 28.0);
    assert_eq!(big.font, FontId(2));
    assert_eq!(big.color, 0xFFFF_0000);
    let small = l.glyphs.iter().find(|g| g.cluster == 0).unwrap();
    assert_eq!(small.size, 14.0);

    // Second line baseline is offset by the first line's height.
    let spans = [Span { text: "BIG\n", style: style(40.0) }, Span { text: "small", style: style(10.0) }];
    let l = layout(&fc, &spans, &LayoutOptions::default());
    assert!((l.lines[0].height - 48.0).abs() < EPS);
    assert!((l.lines[1].top - 48.0).abs() < EPS);
    assert!((l.lines[1].height - 12.0).abs() < EPS);
    let (a, d) = ((1.069f32 * 10.0).round(), (0.293f32 * 10.0).round());
    assert!((l.lines[1].baseline - (48.0 + ((12.0 - (a + d)) / 2.0f32).floor() + a)).abs() < EPS);
    assert!((l.height - 60.0).abs() < EPS);
}

#[test]
fn alignment() {
    let fc = coll();
    let w = width_of(&fc, "hello");
    let l = lay(&fc, "hello", Some(200.0), TextAlign::Center);
    assert!((l.glyphs[0].x - (200.0 - w) / 2.0).abs() < EPS);
    let l = lay(&fc, "hello  ", Some(200.0), TextAlign::End);
    assert!((l.glyphs[0].x - (200.0 - w)).abs() < EPS);
    assert!((l.width - w).abs() < EPS);
    // Without max width, align inside the widest line.
    let wide = width_of(&fc, "a much longer line");
    let l = lay(&fc, "a much longer line\nhello", None, TextAlign::Center);
    assert_eq!(l.glyphs[0].x, 0.0);
    let g = l.lines[1].glyph_start;
    assert!((l.glyphs[g].x - (wide - w) / 2.0).abs() < EPS);
    let l = lay(&fc, "a much longer line\nhello", None, TextAlign::End);
    assert!((l.glyphs[l.lines[1].glyph_start].x - (wide - w)).abs() < EPS);
    // Wrapped lines are aligned individually.
    let l = lay(&fc, "alpha beta gamma", Some(width_of(&fc, "alpha beta") + 1.0), TextAlign::End);
    for ln in &l.lines {
        let x0 = l.glyphs[ln.glyph_start].x;
        assert!((x0 + ln.width - (width_of(&fc, "alpha beta") + 1.0)).abs() < 1e-2);
    }
}

#[test]
fn combining_marks_form_one_unit() {
    let fc = coll();
    let text = "e\u{301}x";
    let l = lay(&fc, text, None, TextAlign::Start);
    let clusters: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    assert_eq!(clusters, [0, 0, 3, 4]);
    assert_eq!(l.caret(1), l.caret(0));
    assert_eq!(l.caret(2), l.caret(0));
    assert!(l.caret(3).0 > 0.0);
    // Never broken between base and mark.
    let text = "e\u{301}e\u{301}e\u{301}";
    let l = lay(&fc, text, Some(1.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 3);
    for ln in &l.lines {
        assert_eq!(ln.end - ln.start, 3);
    }
}

#[test]
fn caret_and_hit_test_round_trip() {
    let fc = coll();
    let text = "The quick brown fox jumps over the lazy dog.\n\nÅngström   \r\nTo be, or not to be: AV Ty.\n";
    for align in [TextAlign::Start, TextAlign::Center, TextAlign::End] {
        for mw in [None, Some(120.0), Some(57.0)] {
            let l = lay(&fc, text, mw, align);
            for (off, _) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
                if text[..off].ends_with('\r') {
                    continue; // between \r and \n: not a caret position
                }
                let (x, top, h) = l.caret(off);
                assert!(h > 0.0);
                let hit = l.hit_test(x, top + h * 0.5);
                assert_eq!(hit, off, "align {align:?} mw {mw:?} offset {off}");
                // Slightly off the exact position still resolves the same way.
                assert_eq!(l.hit_test(x + 0.2, top + 1.0), off);
            }
        }
    }
}

#[test]
fn caret_conventions() {
    let fc = coll();
    let text = "alpha beta gamma";
    let w = width_of(&fc, "alpha beta");
    let l = lay(&fc, text, Some(w + 1.0), TextAlign::Start);
    // Wrap boundary offset belongs to the start of the next line.
    let wrap = l.lines[1].start;
    assert_eq!(wrap, 11);
    let (x, top, _) = l.caret(wrap);
    assert_eq!(x, 0.0);
    assert_eq!(top, l.lines[1].top);
    // Caret before the hanging space sits at the end of "beta".
    let (x, top, _) = l.caret(10);
    assert!((x - w).abs() < EPS);
    assert_eq!(top, 0.0);
    // Far right of a wrapped line: last position on that line, not the next line.
    assert_eq!(l.hit_test(1e6, 5.0), 10);
    // Far right of the last line: text end. Out-of-range y clamps.
    assert_eq!(l.hit_test(1e6, 1e6), text.len());
    assert_eq!(l.hit_test(-50.0, -50.0), 0);
    // Offsets past the end clamp.
    assert_eq!(l.caret(1000), l.caret(text.len()));
    // Midpoint rule: just left of a glyph's middle → before it, right → after it.
    let g0 = &l.glyphs[0];
    let g1 = &l.glyphs[1];
    let mid = (g0.x + g1.x) / 2.0;
    assert_eq!(l.hit_test(mid - 0.1, 5.0), 0);
    assert_eq!(l.hit_test(mid + 0.1, 5.0), 1);

    // Hard break: line end is the newline offset (never past it); trailing spaces count.
    let text = "ab  \ncd";
    let l = lay(&fc, text, None, TextAlign::Start);
    assert_eq!(l.hit_test(1e6, 1.0), 4);
    let end_x = l.caret(4).0;
    assert!(end_x > l.caret(3).0 && l.caret(3).0 > l.caret(2).0);
    assert!((l.lines[0].width - width_of(&fc, "ab")).abs() < EPS);
    // Trailing space on the final line: caret moves past it.
    let l = lay(&fc, "hello ", None, TextAlign::Start);
    assert!(l.caret(6).0 > l.caret(5).0 + 1.0);
    // Inside a multi-byte char snaps to its start.
    let l = lay(&fc, "aéb", None, TextAlign::Start);
    assert_eq!(l.caret(2), l.caret(1));
}

#[test]
fn tabs_and_controls() {
    let fc = coll();
    let l = lay(&fc, "a\tb", None, TextAlign::Start);
    let space = 260.0 * 0.02;
    // (the tab goes on to the first tab stop: 8 spaces from the line start)
    assert!((l.glyphs[2].x - 8.0 * space).abs() < EPS);
    let l = lay(&fc, "a\u{200B}b\u{FEFF}c", None, TextAlign::Start);
    assert_eq!(l.glyphs[1].x, l.glyphs[2].x);
    assert_ne!(l.glyphs[1].glyph, GlyphId(0));
}

// ---- inline boxes ----------------------------------------------------------

fn boxed(offset: usize, width: f32, height: f32, align: InlineAlign) -> InlineBox {
    InlineBox { offset, width, height, align, kind: InlineKind::Lead }
}

fn lay_boxes(fc: &FontCollection, text: &str, boxes: &[InlineBox], max_width: Option<f32>, align: TextAlign) -> TextLayout {
    layout_inline(fc, &[Span { text, style: style(20.0) }], boxes, &LayoutOptions { max_width, align, align_width: None, ..Default::default() })
}

#[test]
fn no_inline_boxes_is_plain_layout() {
    let fc = coll();
    let text = "The quick brown fox. Office AV";
    assert_eq!(lay_boxes(&fc, text, &[], Some(120.0), TextAlign::Center), lay(&fc, text, Some(120.0), TextAlign::Center));
}

#[test]
fn inline_box_takes_room_in_the_line() {
    let fc = coll();
    let plain = lay(&fc, "ab", None, TextAlign::Start);
    let l = lay_boxes(&fc, "ab", &[boxed(1, 30.0, 10.0, InlineAlign::Baseline(10.0))], None, TextAlign::Start);
    let a = width_of(&fc, "a");
    // the box sits between a and b; it adds no glyph and no text byte
    assert_eq!(l.glyphs.len(), plain.glyphs.len());
    assert_eq!(l.text_len, 2);
    assert_eq!(l.inlines.len(), 1);
    assert!((l.inlines[0].x - a).abs() < EPS);
    assert!((l.glyphs[1].x - (a + 30.0)).abs() < EPS);
    assert!((l.width - (a + 30.0 + width_of(&fc, "b"))).abs() < EPS);
    // a small box stands on the baseline and leaves the line as it was
    assert_eq!(l.lines[0].height, plain.lines[0].height);
    assert!((l.inlines[0].y - (l.lines[0].baseline - 10.0)).abs() < EPS);
    assert_eq!(l.inlines[0].line, 0);
}

#[test]
fn inline_box_wraps_like_a_word() {
    let fc = coll();
    let text = "aaa  b";
    let b = [boxed(4, 40.0, 10.0, InlineAlign::Baseline(10.0))];
    let first = lay(&fc, "aaa ", None, TextAlign::Start).caret(4).0;
    // room for "aaa " and the box
    let l = lay_boxes(&fc, text, &b, Some(first + 41.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!(l.inlines[0].line, 0);
    assert!((l.inlines[0].x - first).abs() < EPS);
    assert!((l.lines[0].width - (first + 40.0)).abs() < EPS);
    // one pixel too narrow: the box goes to the next line, like a word
    let l = lay_boxes(&fc, text, &b, Some(first + 39.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!((l.inlines[0].line, l.inlines[0].x), (1, 0.0));
    assert!((l.lines[0].width - width_of(&fc, "aaa")).abs() < EPS);
    assert!(l.inlines[0].y >= l.lines[1].top);
}

#[test]
fn inline_box_sticks_to_letters_and_punctuation() {
    let fc = coll();
    // "x[box]. yyy": no break between x, the box and the full stop
    let text = "aaa x. yyy";
    let b = [boxed(5, 40.0, 10.0, InlineAlign::Baseline(10.0))];
    let l = lay_boxes(&fc, text, &b, Some(width_of(&fc, "aaa x") + 20.0), TextAlign::Start);
    assert_eq!(line_text(text, &l.lines[0]), "aaa ");
    assert_eq!(l.inlines[0].line, 1);
    assert!((l.inlines[0].x - width_of(&fc, "x")).abs() < EPS);
    assert!(line_text(text, &l.lines[1]).starts_with("x."));
}

#[test]
fn boxes_alone_break_when_nothing_else_fits() {
    let fc = coll();
    let b: Vec<InlineBox> = (0..3).map(|_| boxed(0, 40.0, 12.0, InlineAlign::Baseline(12.0))).collect();
    let l = layout_inline(&fc, &[], &b, &LayoutOptions { max_width: Some(90.0), align: TextAlign::Start, align_width: None, ..Default::default() });
    assert_eq!(l.lines.len(), 2);
    let at: Vec<(usize, f32, f32)> = l.inlines.iter().map(|p| (p.line, p.x, p.y)).collect();
    assert_eq!(at, [(0, 0.0, 0.0), (0, 40.0, 0.0), (1, 0.0, 12.0)]);
    // lines of boxes only are as tall as the boxes
    assert_eq!((l.width, l.height), (80.0, 24.0));
}

fn atomic(offset: usize, width: f32) -> InlineBox {
    InlineBox { offset, width, height: 12.0, align: InlineAlign::Baseline(12.0), kind: InlineKind::Atomic }
}

fn room(offset: usize, width: f32, kind: InlineKind) -> InlineBox {
    InlineBox { offset, width, height: 0.0, align: InlineAlign::Baseline(0.0), kind }
}

fn box_lines(l: &TextLayout) -> Vec<usize> {
    l.inlines.iter().map(|p| p.line).collect()
}

// Gap 602: a line breaks before and after an atomic inline (CSS Text 3,
// 5.1), also with no space there.
#[test]
fn atomic_boxes_with_no_space_wrap() {
    let fc = coll();
    let b: Vec<InlineBox> = (0..3).map(|_| atomic(0, 40.0)).collect();
    let opts = |w: f32, word_break: WordBreak| LayoutOptions { max_width: Some(w), word_break, align: TextAlign::Start, align_width: None, ..Default::default() };
    let l = layout_inline(&fc, &[], &b, &opts(50.0, WordBreak::Normal));
    assert_eq!(box_lines(&l), [0, 1, 2]);
    let l = layout_inline(&fc, &[], &b, &opts(90.0, WordBreak::Normal));
    assert_eq!(box_lines(&l), [0, 0, 1]);
    // word-break and overflow-wrap do not change the places to break
    for wb in [WordBreak::KeepAll, WordBreak::BreakAll] {
        assert_eq!(box_lines(&layout_inline(&fc, &[], &b, &opts(50.0, wb))), [0, 1, 2]);
    }
    let l = layout_inline(&fc, &[], &b, &LayoutOptions { keep_words: true, ..opts(50.0, WordBreak::Normal) });
    assert_eq!(box_lines(&l), [0, 1, 2]);
    // with no width to break at (white-space: nowrap) they stay on one line
    let l = layout_inline(&fc, &[], &b, &LayoutOptions { max_width: None, align: TextAlign::Start, align_width: None, ..Default::default() });
    assert_eq!(box_lines(&l), [0, 0, 0]);
}

#[test]
fn atomic_box_breaks_from_letters_with_no_space() {
    let fc = coll();
    let text = "abc";
    let w = width_of(&fc, text);
    // after the letters
    let l = lay_boxes(&fc, text, &[atomic(3, 40.0)], Some(w + 10.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!(line_text(text, &l.lines[0]), "abc");
    assert_eq!((l.inlines[0].line, l.inlines[0].x), (1, 0.0));
    // before the letters
    let l = lay_boxes(&fc, text, &[atomic(0, 40.0)], Some(w + 10.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!(l.inlines[0].line, 0);
    assert_eq!(line_text(text, &l.lines[1]), "abc");
}

#[test]
fn atomic_box_holds_on_to_punctuation() {
    let fc = coll();
    // "aaa x[box]. yyy": a break between x and the box, none before the full stop
    let text = "aaa x. yyy";
    let l = lay_boxes(&fc, text, &[atomic(5, 40.0)], Some(width_of(&fc, "aaa x") + 20.0), TextAlign::Start);
    assert_eq!(line_text(text, &l.lines[0]), "aaa x");
    assert_eq!((l.inlines[0].line, l.inlines[0].x), (1, 0.0));
    assert!(line_text(text, &l.lines[1]).starts_with(". "));
    // no break after an opening bracket or a no-break space, or before a
    // hyphen or a no-break space (the first line: where the line breaks
    // before the box)
    let room = Some(width_of(&fc, "aaa ") + 30.0);
    for (text, at, first, holds) in [("aaa (x", 5, "aaa ", false), ("aaa x-y", 5, "aaa x", true), ("aaa x\u{a0}y", 6, "aaa ", false), ("aaa x\u{a0}y", 5, "aaa x", true), ("aaa x\"y", 5, "aaa x", true)] {
        let l = lay_boxes(&fc, text, &[atomic(at, 40.0)], room, TextAlign::Start);
        assert_eq!(line_text(text, &l.lines[0]), first, "{text:?}");
        // the box and the character after it are on one line
        if holds {
            let next = l.lines.iter().position(|li| li.start <= at && at < li.end).unwrap();
            assert_eq!(l.inlines[0].line, next, "{text:?}");
        }
    }
}

#[test]
fn room_of_spans_goes_with_its_side() {
    let fc = coll();
    let text = "ab";
    let w = width_of(&fc, "a");
    // "a</span>[box]": the end of the span stays with the a
    let l = lay_boxes(&fc, text, &[room(1, 5.0, InlineKind::Trail), atomic(1, 40.0)], Some(w + 20.0), TextAlign::Start);
    assert_eq!(box_lines(&l), [0, 1]);
    // "[box]<span>b": the start of the span goes with the b
    let l = lay_boxes(&fc, text, &[atomic(1, 40.0), room(1, 5.0, InlineKind::Lead)], Some(w + 41.0), TextAlign::Start);
    assert_eq!(box_lines(&l), [0, 1]);
    assert_eq!(line_text(text, &l.lines[1]), "b");
    // "<span>[box]</span>b": the box keeps the room on both sides
    let l = lay_boxes(&fc, text, &[room(1, 5.0, InlineKind::Lead), atomic(1, 40.0), room(1, 5.0, InlineKind::Trail)], Some(w + 51.0), TextAlign::Start);
    assert_eq!(box_lines(&l), [0, 0, 0]);
    assert_eq!(line_text(text, &l.lines[1]), "b");
}

#[test]
fn tall_inline_box_grows_its_line() {
    let fc = coll();
    let text = "aa bb cc";
    let plain = lay(&fc, text, Some(width_of(&fc, "aa bb")), TextAlign::Start);
    assert_eq!(plain.lines.len(), 2);
    let (h, asc) = (plain.lines[0].height, plain.lines[0].baseline);

    // on the baseline: the line grows up, the text moves down with it
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 50.0, InlineAlign::Baseline(50.0))], Some(width_of(&fc, "aa bb") + 5.0), TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert!((l.lines[0].baseline - 50.0).abs() < EPS);
    assert!((l.lines[0].height - (50.0 + h - asc)).abs() < EPS);
    assert_eq!(l.inlines[0].y, 0.0);
    assert_eq!(l.glyphs[0].y, l.lines[0].baseline);
    // the second line is not changed, only moved
    assert!((l.lines[1].height - h).abs() < EPS);
    assert!((l.lines[1].top - l.lines[0].height).abs() < EPS);
    assert!((l.height - (l.lines[0].height + h)).abs() < EPS);

    // a baseline inside the box: it hangs below the text baseline
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 50.0, InlineAlign::Baseline(10.0))], None, TextAlign::Start);
    assert!((l.lines[0].baseline - asc).abs() < EPS);
    assert!((l.lines[0].height - (asc + 40.0)).abs() < EPS);
    assert!((l.inlines[0].y - (asc - 10.0)).abs() < EPS);

    // top: the line grows down; bottom: it grows up
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 60.0, InlineAlign::Top)], None, TextAlign::Start);
    assert_eq!((l.lines[0].height, l.lines[0].baseline, l.inlines[0].y), (60.0, asc, 0.0));
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 60.0, InlineAlign::Bottom)], None, TextAlign::Start);
    assert_eq!((l.lines[0].height, l.inlines[0].y), (60.0, 0.0));
    assert!((l.lines[0].baseline - (60.0 - (h - asc))).abs() < EPS);
    // a short top or bottom box changes nothing
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 8.0, InlineAlign::Bottom)], None, TextAlign::Start);
    assert_eq!((l.lines[0].height, l.lines[0].baseline), (h, asc));
    assert!((l.inlines[0].y - (h - 8.0)).abs() < EPS);
    // middle: a short box sits in the middle of the line, a tall one
    // grows the line on both sides alike
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 6.0, InlineAlign::Middle)], None, TextAlign::Start);
    assert_eq!((l.lines[0].height, l.lines[0].baseline), (h, asc));
    assert!((l.inlines[0].y - (h - 6.0) / 2.0).abs() < EPS);
    let l = lay_boxes(&fc, text, &[boxed(3, 5.0, 60.0, InlineAlign::Middle)], None, TextAlign::Start);
    assert!((l.lines[0].height - 60.0).abs() < EPS && l.inlines[0].y.abs() < EPS);
    assert!((l.lines[0].baseline - (asc + (60.0 - h) / 2.0)).abs() < EPS);
}

#[test]
fn inline_boxes_follow_the_alignment_and_the_end_of_the_text() {
    let fc = coll();
    // offsets past the text end are placed after the text
    let b = [boxed(0, 10.0, 10.0, InlineAlign::Baseline(10.0)), boxed(99, 20.0, 10.0, InlineAlign::Baseline(10.0))];
    let w = width_of(&fc, "ab");
    let l = lay_boxes(&fc, "ab", &b, Some(200.0), TextAlign::End);
    let start = 200.0 - (w + 30.0);
    assert!((l.inlines[0].x - start).abs() < EPS);
    assert!((l.glyphs[0].x - (start + 10.0)).abs() < EPS);
    assert!((l.inlines[1].x - 180.0).abs() < EPS);
    // a box before a line break stays on the first line
    let l = lay_boxes(&fc, "a\nb", &[boxed(1, 10.0, 10.0, InlineAlign::Baseline(10.0))], None, TextAlign::Start);
    assert_eq!(l.lines.len(), 2);
    assert_eq!(l.inlines[0].line, 0);
    assert!((l.lines[0].width - (width_of(&fc, "a") + 10.0)).abs() < EPS);
}

#[test]
#[ignore]
fn perf_layout_10k_chars() {
    let fc = coll();
    let para = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. ";
    let mut text = String::new();
    while text.len() < 10_000 {
        text.push_str(para);
    }
    text.truncate(10_000);
    let spans = [Span { text: &text, style: style(16.0) }];
    let opts = LayoutOptions { max_width: Some(400.0), align: TextAlign::Start, align_width: None, ..Default::default() };
    let l = layout(&fc, &spans, &opts);
    let iters = 300;
    let t = rf_util::time::Instant::now();
    let mut lines = 0;
    for _ in 0..iters {
        lines += layout(&fc, &spans, &opts).lines.len();
    }
    let per = t.elapsed() / iters;
    println!("layout of {} chars ({} lines, {} glyphs): {:?} per call", text.len(), l.lines.len(), l.glyphs.len(), per);
    assert_eq!(lines, l.lines.len() * iters as usize);

    // Text full of f-ligatures (ff, fi, fl, ffi, ffl).
    let lig_para = "The office staff fly a fluffy affable waffle off the fifth floor; officials scoff. ";
    let mut lig_text = String::new();
    while lig_text.len() < 10_000 {
        lig_text.push_str(lig_para);
    }
    lig_text.truncate(10_000);
    let spans = [Span { text: &lig_text, style: style(16.0) }];
    let t = rf_util::time::Instant::now();
    for _ in 0..iters {
        std::hint::black_box(layout(&fc, &spans, &opts));
    }
    println!("layout of {} chars with many ligatures: {:?} per call", lig_text.len(), t.elapsed() / iters);

    // Many short layouts (a text field lays out one paragraph per call).
    let short = "- oat milk, coffee beans and bread for the weekend";
    let spans = [Span { text: short, style: style(14.0) }];
    let t = rf_util::time::Instant::now();
    let calls = 100_000;
    for _ in 0..calls {
        std::hint::black_box(layout(&fc, std::hint::black_box(&spans), &opts));
    }
    println!("layout of {} chars: {:?} per call", short.len(), t.elapsed() / calls);

    let f = regular();
    let (a, v) = (f.glyph_id('A').unwrap(), f.glyph_id('V').unwrap());
    let t = rf_util::time::Instant::now();
    let mut s = 0.0;
    for _ in 0..100_000 {
        s += f.kerning(std::hint::black_box(a), std::hint::black_box(v));
    }
    println!("kerning lookup: {:?}", t.elapsed() / 100_000);
    let t = rf_util::time::Instant::now();
    for c in (0..100_000u32).map(|i| char::from_u32(0x20 + i % 0x2000).unwrap_or('a')) {
        s += f.glyph_id(std::hint::black_box(c)).map_or(0.0, |g| g.0 as f32);
    }
    println!("cmap lookup: {:?}", t.elapsed() / 100_000);
    std::hint::black_box(s);
}

#[test]
fn text_block_stacks_paragraphs() {
    use std::sync::Arc;
    let fc = coll();
    let text = "first line\n\nthe third paragraph wraps here";
    let parts: Vec<Arc<TextLayout>> = text.split('\n').map(|p| Arc::new(lay(&fc, p, Some(120.0), TextAlign::Start))).collect();
    let whole = lay(&fc, text, Some(120.0), TextAlign::Start);
    let b = TextBlock::new(parts);
    assert_eq!(b.text_len, text.len());
    assert_eq!(b.len(), 3);
    assert!((b.height - whole.height).abs() < EPS, "same height as one layout");
    // carets, hit tests and lines match the layout of the whole text
    for i in 0..=text.len() {
        let (x, top, h) = b.caret(i);
        let (wx, wtop, wh) = whole.caret(i);
        assert!((x - wx).abs() < EPS && (top - wtop).abs() < EPS && (h - wh).abs() < EPS, "caret {i}");
        assert_eq!(b.hit_test(x, top + h * 0.5), whole.hit_test(x, top + h * 0.5), "hit test at caret {i}");
    }
    let third = b.line_of(text.len(), false).unwrap();
    assert!(!third.soft && third.end == text.len());
    let wrapped = b.line_of(12, false).unwrap();
    assert!(wrapped.soft, "the third paragraph wraps");
    assert_eq!(wrapped.start, 12);
    // the end of the wrapped line: the start of the next line, or (upstream) the end of this one
    let next = b.line_of(wrapped.end, false).unwrap();
    assert_eq!(next.start, wrapped.end);
    assert_eq!(b.line_of(wrapped.end, true), Some(wrapped));
    let (ux, utop, _) = b.caret_at(wrapped.end, true);
    assert_eq!((ux, utop), (wrapped.width, wrapped.top));
    assert_eq!(b.caret_at(wrapped.end, false).1, next.top);
    // a click right of the wrapped line's text lands at its end, upstream
    assert_eq!(b.hit(wrapped.width + 5.0, wrapped.top + 1.0), (wrapped.end, true));
    assert_eq!(b.hit(1.0, wrapped.top + 1.0), (wrapped.start, false));
    let lines: Vec<_> = b.lines_in(0.0, b.height).map(|(_, l)| l.start).collect();
    assert_eq!(lines, whole.lines.iter().map(|l| l.start).collect::<Vec<_>>());
    // a band holds only what reaches into it
    let first_h = b.paragraph(0).unwrap().layout.height;
    assert_eq!(b.visible(first_h + 1.0, first_h + 2.0).count(), 1);
    // a splice moves the paragraphs after it
    let mut c = b.clone();
    c.splice(1..2, vec![Arc::new(lay(&fc, "new", Some(120.0), TextAlign::Start)), Arc::new(lay(&fc, "x", Some(120.0), TextAlign::Start))]);
    assert_eq!((c.len(), c.text_len), (4, text.len() + 5));
    assert_eq!(c.paragraph(3).unwrap().start, b.paragraph(2).unwrap().start + 5);
    assert_eq!(b.lines_in(0.0, 1.0).count(), 1);
}

/// Text keeps its fractional width (no rounding to whole pixels), and laid
/// out again at the width of its widest line it keeps the same lines: the
/// layout engine does that with fit-content and max-content widths, often
/// after adding and taking away padding (a float round trip).
#[test]
fn text_laid_out_at_its_own_width_keeps_its_lines() {
    let fc = coll();
    let words = ["Lit", "tonight's", "Who", "knew?", "a", "drama.", "Reality", "fi", "WAVE", "AVATAR", "1234", "...", "Ty", "off-line"];
    let mut r = rf_util::Rng::new(7);
    let mut fractional = 0;
    for case in 0..400 {
        let n = 1 + r.below(9);
        let text: Vec<&str> = (0..n).map(|_| words[r.below(words.len())]).collect();
        let text = text.join(if r.below(5) == 0 { "  " } else { " " });
        let size = [11.0, 13.3, 14.0, 15.5, 17.0, 28.0][r.below(6)];
        let st = TextStyle { size, letter_spacing: [0.0, 0.3, -0.4, 1.25][r.below(4)], word_spacing: [0.0, 2.5][r.below(2)], kerning: r.below(4) != 0, font: FontId(if r.below(3) == 0 { 2 } else { 0 }), ..TextStyle::default() };
        let spans = [Span { text: &text, style: st }];
        let at = |w: Option<f32>| layout(&fc, &spans, &LayoutOptions { max_width: w, ..Default::default() });
        let one = at(None);
        fractional += (one.width.fract() != 0.0) as usize;
        let room = 20.0 + r.below(200) as f32 + 0.37;
        let wrapped = at(Some(room));
        let starts = |l: &TextLayout| l.lines.iter().map(|l| l.start).collect::<Vec<_>>();
        for (base, w) in [(&one, one.width), (&wrapped, wrapped.width)] {
            // (the same width after a round trip through padding)
            for again in [w, (w + 24.37) - 24.37, (w + 1000.1) - 1000.1, w * (1.0 - 1e-6)] {
                let l = at(Some(again));
                assert_eq!(starts(&l), starts(base), "case {case}: {text:?} at {again} (measured {w})");
            }
        }
    }
    assert!(fractional > 300, "widths keep their fractions: {fractional} of 400");
}
