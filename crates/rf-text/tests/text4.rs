//! The layout options behind the text properties of CSS Text 4:
//! `hyphens: auto` and `hyphenate-character`, `line-break`,
//! `text-align-last`, `text-wrap-style: pretty` and `text-box`.

mod common;
use common::*;
use rf_text::*;

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    fc.add(regular());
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
#[cfg(feature = "hyphenation")]
fn hyphenate_breaks_inside_words_and_shows_a_hyphen() {
    let fc = coll();
    let text = "hyphenation typography";
    let o = LayoutOptions { max_width: Some(90.0), keep_words: true, ..Default::default() };
    let plain = lay(&fc, text, o);
    assert_eq!(lines(text, &plain), ["hyphenation ", "typography"]);
    let h = lay(&fc, text, LayoutOptions { hyphenate: true, ..o });
    let ls = lines(text, &h);
    assert!(ls.len() > 2, "{ls:?}");
    let breaks = hyphenation_breaks(text);
    for l in &h.lines[..h.lines.len() - 1] {
        if text.as_bytes()[l.end - 1] != b' ' {
            assert!(breaks.contains(&l.end), "{ls:?}");
            // the last glyph is the hyphen, after the letters
            let (hy, before) = (h.glyphs[l.glyph_end - 1], h.glyphs[l.glyph_end - 2]);
            assert_eq!(hy.glyph, fc.get(hy.font).unwrap().glyph_id('-').unwrap());
            assert!(hy.x > before.x);
        }
        assert!(l.width <= 90.0 + 1e-3, "{ls:?}");
    }
    // the text is the same: one glyph per character plus the places
    // that did not break (no width), and the caret works
    assert_eq!(h.text_len, text.len());
    assert!(h.caret(text.len()).0 > 0.0);
    // without a width nothing changes
    let free = lay(&fc, text, LayoutOptions { hyphenate: true, ..Default::default() });
    let free_plain = lay(&fc, text, LayoutOptions::default());
    assert_eq!(free.width, free_plain.width);
    assert_eq!(free.lines.len(), 1);
}

#[test]
#[cfg(feature = "hyphenation")]
fn the_hyphen_can_be_other_characters() {
    let fc = coll();
    let text = "hyphenation";
    let o = LayoutOptions { max_width: Some(70.0), keep_words: true, hyphenate: true, ..Default::default() };
    let eq = lay(&fc, text, LayoutOptions { hyphen: ['=', '\0', '\0', '\0'], ..o });
    let first = eq.lines[0];
    assert_eq!(eq.glyphs[first.glyph_end - 1].glyph, fc.get(eq.glyphs[0].font).unwrap().glyph_id('=').unwrap());
    // two characters: two glyphs at the end of each broken line, and the
    // next line starts after them
    let two = lay(&fc, text, LayoutOptions { hyphen: ['=', '=', '\0', '\0'], ..o });
    let eq_glyph = eq.glyphs[first.glyph_end - 1].glyph;
    for w in two.lines.windows(2) {
        let (a, b) = (two.glyphs[w[0].glyph_end - 2], two.glyphs[w[0].glyph_end - 1]);
        assert_eq!((a.glyph, b.glyph), (eq_glyph, eq_glyph));
        assert!(b.x > a.x);
        assert_eq!(w[1].glyph_start, w[0].glyph_end);
        assert!(w[0].width <= 70.0 + 1e-3, "the line fits with its hyphen");
    }
    assert_eq!(two.lines.last().unwrap().glyph_end, two.glyphs.len());
    // at a soft hyphen too
    let soft = "hyphen\u{AD}ation";
    // (a width where "hyphen=" just fits: the line breaks only where it fits with its hyphen)
    let room = lay(&fc, "hyphen=", LayoutOptions::default()).width + 1.0;
    let s = lay(&fc, soft, LayoutOptions { max_width: Some(room), keep_words: true, hyphen: ['=', '\0', '\0', '\0'], ..Default::default() });
    let s2 = lay(&fc, soft, LayoutOptions { max_width: Some(room - 2.0), keep_words: true, hyphen: ['=', '\0', '\0', '\0'], ..Default::default() });
    assert_eq!(lines(soft, &s2), [soft]);
    assert_eq!(lines(soft, &s), ["hyphen\u{AD}", "ation"]);
    assert_eq!(s.glyphs[s.lines[0].glyph_end - 1].glyph, fc.get(s.glyphs[0].font).unwrap().glyph_id('=').unwrap());
}

#[test]
fn pretty_moves_a_word_to_a_lonely_last_line() {
    let fc = coll();
    let text = "aaa bbb ccc ddd eee";
    // a width where four words fit and the fifth is alone
    let four = lay(&fc, "aaa bbb ccc ddd", LayoutOptions::default()).width;
    let o = LayoutOptions { max_width: Some(four + 2.0), ..Default::default() };
    assert_eq!(lines(text, &lay(&fc, text, o)), ["aaa bbb ccc ddd ", "eee"]);
    let p = lay(&fc, text, LayoutOptions { pretty: true, ..o });
    assert_eq!(lines(text, &p), ["aaa bbb ccc ", "ddd eee"]);
    // a last line that is not short, and one line, stay as they are
    let t2 = "aaa bbb ccc ddd eee fff ggg";
    assert_eq!(lines(t2, &lay(&fc, t2, LayoutOptions { pretty: true, ..o })), lines(t2, &lay(&fc, t2, o)));
    assert_eq!(lay(&fc, "aaa", LayoutOptions { pretty: true, ..o }).lines.len(), 1);
    // a word that would not fit with the last one stays
    let t3 = "aaa bbb ccc ddd eeeeeeeeeeeeee";
    let narrow = lay(&fc, "eeeeeeeeeeeeee", LayoutOptions::default()).width;
    let o3 = LayoutOptions { max_width: Some(narrow.max(four) + 2.0), ..Default::default() };
    let plain = lay(&fc, t3, o3);
    let pretty = lay(&fc, t3, LayoutOptions { pretty: true, ..o3 });
    assert!(pretty.lines.iter().all(|l| l.width <= o3.max_width.unwrap() + 1e-3));
    assert_eq!(pretty.lines.len(), plain.lines.len());
}

/// `pretty` moves the breaks of the last lines, as Chromium does: a break
/// moves one word at most, the lines are as many as the plain ones, none is
/// wider than the room, and the last line is not short when it moves; a
/// last line that is not short makes no change. At some width two breaks
/// move together.
#[test]
fn pretty_balances_the_last_lines() {
    let fc = coll();
    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi";
    let (mut two, mut changed) = (false, false);
    for w in (60..300).step_by(2) {
        let o = LayoutOptions { max_width: Some(w as f32), ..Default::default() };
        let plain = lay(&fc, text, o);
        let pretty = lay(&fc, text, LayoutOptions { pretty: true, ..o });
        assert_eq!(plain.lines.len(), pretty.lines.len(), "width {w}");
        assert!(pretty.lines.iter().all(|l| l.width <= w as f32 + 1e-3), "width {w}");
        let moved: Vec<usize> = (1..plain.lines.len()).filter(|&i| plain.lines[i].start != pretty.lines[i].start).collect();
        if moved.is_empty() {
            continue;
        }
        changed = true;
        two |= moved.len() >= 2;
        // (at most the last four lines, a word at most)
        assert!(moved.iter().all(|&i| i + 4 >= plain.lines.len()), "width {w}");
        for &i in &moved {
            let (a, b) = (plain.lines[i].start, pretty.lines[i].start);
            let (lo, hi) = (a.min(b), a.max(b));
            assert!(text[lo..hi].split_whitespace().count() == 1, "width {w}: a break moves one word: {:?}", &text[lo..hi]);
        }
        let last = pretty.lines.last().unwrap();
        assert!(last.width >= 0.4 * w as f32 - 1e-3, "width {w}: the last line is not short");
    }
    assert!(changed && two, "{changed} {two}");
}

#[test]
fn text_align_last_aligns_the_last_line_of_each_paragraph() {
    let fc = coll();
    let text = "one two three four five six\nseven eight nine ten eleven";
    let o = LayoutOptions { max_width: Some(150.0), align: TextAlign::Justify, ..Default::default() };
    let plain = lay(&fc, text, o);
    let ends: Vec<usize> = (0..plain.lines.len()).filter(|&i| i + 1 == plain.lines.len() || plain.lines[i + 1].start > plain.lines[i].end).collect();
    assert!(ends.len() == 2, "{:?}", lines(text, &plain));
    let center = lay(&fc, text, LayoutOptions { align_last: Some(TextAlign::Center), ..o });
    for (i, l) in center.lines.iter().enumerate() {
        if ends.contains(&i) {
            assert!((l.x - (150.0 - l.width) / 2.0).abs() < 0.5, "{i}: {l:?}");
        } else {
            assert!((l.width - 150.0).abs() < 0.5, "{i}: {l:?}");
        }
    }
    let all = lay(&fc, text, LayoutOptions { align_last: Some(TextAlign::Justify), ..o });
    assert!(all.lines.iter().all(|l| (l.width - 150.0).abs() < 0.5));
    assert_eq!(LayoutOptions { align: TextAlign::Justify, ..Default::default() }.last_align(), TextAlign::Start);
    assert_eq!(LayoutOptions { align: TextAlign::Center, ..Default::default() }.last_align(), TextAlign::Center);
}

#[test]
fn line_break_modes() {
    let fc = coll();
    // a small kana does not start a line with strict
    let jp = "ああああっあああっああっああっ";
    for w in 20..120 {
        // (keep_words: no break where the rules allow none)
        let o = LayoutOptions { max_width: Some(w as f32), keep_words: true, ..Default::default() };
        let s = lay(&fc, jp, LayoutOptions { line_break: LineBreak::Strict, ..o });
        assert!(s.lines.iter().skip(1).all(|l| !jp[l.start..].starts_with('っ')), "{w}");
        let n = lay(&fc, jp, o);
        let lo = lay(&fc, jp, LayoutOptions { line_break: LineBreak::Loose, ..o });
        assert_eq!(lines(jp, &n), lines(jp, &lo), "{w}");
    }
    // anywhere: a break before punctuation and inside words
    let t = "ab.cd";
    let o = LayoutOptions { max_width: Some(1.0), keep_words: true, ..Default::default() };
    assert_eq!(lay(&fc, t, o).lines.len(), 1);
    let any = lay(&fc, t, LayoutOptions { line_break: LineBreak::Anywhere, ..o });
    assert_eq!(lines(t, &any), ["a", "b", ".", "c", "d"]);
}

#[test]
fn trim_cuts_above_the_first_and_below_the_last_line() {
    let fc = coll();
    let text = "Hg\nHg";
    let plain = lay(&fc, text, LayoutOptions::default());
    let m = fc.get(plain.glyphs[0].font).unwrap().metrics();
    let em = 20.0 / m.units_per_em as f32;
    assert!(m.cap_height > 0.0 && m.x_height > 0.0, "the font says its heights");
    let trim = |over, alphabetic, start, end| lay(&fc, text, LayoutOptions { trim: TextBoxTrim { start, end, over, alphabetic }, ..Default::default() });
    let cap = trim(TrimOver::Cap, true, true, true);
    assert!((cap.lines[0].baseline - m.cap_height * em).abs() < 1e-3, "{:?}", cap.lines[0]);
    let last = cap.lines[1];
    assert!((cap.height - last.baseline).abs() < 1e-3, "the box ends at the last baseline");
    // the lines keep their distance, the glyphs move with them
    assert!((cap.lines[1].baseline - cap.lines[0].baseline - (plain.lines[1].baseline - plain.lines[0].baseline)).abs() < 1e-3);
    assert!((cap.glyphs[0].y - cap.lines[0].baseline).abs() < 1e-3);
    let ex = trim(TrimOver::Ex, false, true, false);
    assert!((ex.lines[0].baseline - m.x_height * em).abs() < 1e-3);
    assert!((plain.height - ex.height - (plain.lines[0].baseline - ex.lines[0].baseline)).abs() < 1e-3);
    let none = trim(TrimOver::Cap, true, false, false);
    assert_eq!(none.height, plain.height);
}
