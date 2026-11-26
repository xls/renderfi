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
    layout(fc, &[Span { text, style: style(20.0) }], &LayoutOptions { max_width, align })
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
    // ascent 1.069em, descent 0.293em, line-height 1.2em.
    let (a, d, lh) = (1.069 * 20.0, 0.293 * 20.0, 24.0);
    let hl = (lh - (a + d)) / 2.0;
    assert!((l.lines[0].baseline - (hl + a)).abs() < EPS);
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
        &LayoutOptions { max_width: Some(5.0), align: TextAlign::Center },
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
    let (a, d) = (1.069 * 28.0, 0.293 * 28.0);
    let hl = (33.6 - (a + d)) / 2.0;
    assert!((ln.baseline - (hl + a)).abs() < EPS);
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
    let (a, d) = (1.069 * 10.0, 0.293 * 10.0);
    assert!((l.lines[1].baseline - (48.0 + (12.0 - (a + d)) / 2.0 + a)).abs() < EPS);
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
    assert!((l.glyphs[2].x - l.glyphs[1].x - 4.0 * space).abs() < EPS);
    let l = lay(&fc, "a\u{200B}b\u{FEFF}c", None, TextAlign::Start);
    assert_eq!(l.glyphs[1].x, l.glyphs[2].x);
    assert_ne!(l.glyphs[1].glyph, GlyphId(0));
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
    let opts = LayoutOptions { max_width: Some(400.0), align: TextAlign::Start };
    let l = layout(&fc, &spans, &opts);
    let iters = 300;
    let t = std::time::Instant::now();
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
    let t = std::time::Instant::now();
    for _ in 0..iters {
        std::hint::black_box(layout(&fc, &spans, &opts));
    }
    println!("layout of {} chars with many ligatures: {:?} per call", lig_text.len(), t.elapsed() / iters);

    let f = regular();
    let (a, v) = (f.glyph_id('A').unwrap(), f.glyph_id('V').unwrap());
    let t = std::time::Instant::now();
    let mut s = 0.0;
    for _ in 0..100_000 {
        s += f.kerning(std::hint::black_box(a), std::hint::black_box(v));
    }
    println!("kerning lookup: {:?}", t.elapsed() / 100_000);
    let t = std::time::Instant::now();
    for c in (0..100_000u32).map(|i| char::from_u32(0x20 + i % 0x2000).unwrap_or('a')) {
        s += f.glyph_id(std::hint::black_box(c)).map_or(0.0, |g| g.0 as f32);
    }
    println!("cmap lookup: {:?}", t.elapsed() / 100_000);
    std::hint::black_box(s);
}
