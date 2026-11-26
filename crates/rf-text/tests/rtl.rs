//! Right-to-left and mixed text: visual order, Arabic joining, lam-alef,
//! marks, mirrored brackets, carets, hit testing and selections. Uses the
//! small fonts under `tests/fonts` (see `scripts/make_test_bidi_fonts.py`).

use rf_text::{Direction, Font, FontCollection, FontId, GlyphId, LayoutOptions, Span, TextAlign, TextLayout, TextStyle, layout};

fn font(path: &str) -> Font {
    let path = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

/// Noto Sans with the Arabic and Hebrew fonts as fallbacks: (fonts, sans, arabic, hebrew).
fn coll() -> (FontCollection, FontId, FontId, FontId) {
    let mut fc = FontCollection::new();
    let sans = fc.add(font("../../assets/fonts/NotoSans-Regular.ttf"));
    let arabic = fc.add(font("tests/fonts/NotoSansArabicUI-subset.ttf"));
    let hebrew = fc.add(font("tests/fonts/NotoSansHebrew-subset.ttf"));
    fc.set_fallbacks(vec![sans, arabic, hebrew]);
    (fc, sans, arabic, hebrew)
}

fn lay_with(text: &str, options: &LayoutOptions) -> TextLayout {
    let style = TextStyle { font: FontId(0), size: 20.0, ..TextStyle::default() };
    layout(&coll().0, &[Span { text, style }], options)
}

/// The direction comes from the text.
fn lay(text: &str) -> TextLayout {
    lay_with(text, &LayoutOptions { direction: Direction::Auto, ..Default::default() })
}

fn rtl(text: &str) -> TextLayout {
    lay_with(text, &LayoutOptions { direction: Direction::Rtl, ..Default::default() })
}

/// The clusters of the glyphs from left to right, each once.
fn visual_clusters(l: &TextLayout) -> Vec<usize> {
    let mut v: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    v.dedup();
    v
}

/// The glyph drawn for the character at byte `cluster`: the first one of
/// the Arabic or Hebrew font, else the first one (joiners that are not
/// drawn are space glyphs of the text font).
fn glyph_at(l: &TextLayout, cluster: usize) -> GlyphId {
    let mut unit = l.glyphs.iter().filter(|g| g.cluster == cluster);
    let first = unit.next().unwrap();
    if first.font == FontId(0) { unit.find(|g| g.font != FontId(0)).unwrap_or(first).glyph } else { first.glyph }
}

#[test]
fn left_to_right_text_has_no_runs() {
    for text in ["plain text", "déjà vu, 123", "日本語 😀", ""] {
        let l = lay(text);
        assert!(l.runs.is_empty(), "{text}");
        assert!(l.lines.iter().all(|ln| !ln.rtl && ln.x == 0.0));
    }
}

#[test]
fn hebrew_in_english_is_turned_around() {
    // bytes: a0 b1 c2 ' '3 alef4 bet6 gimel8 ' '10 d11 e12 f13, end 14
    let l = lay("abc אבג def");
    assert_eq!(visual_clusters(&l), [0, 1, 2, 3, 8, 6, 4, 10, 11, 12, 13, 14]);
    let levels: Vec<u8> = l.runs.iter().map(|r| r.level).collect();
    assert_eq!(levels, [0, 1, 0]);
    assert_eq!((l.runs[1].start, l.runs[1].end), (4, 10));
    // the runs touch, from left to right
    for w in l.runs.windows(2) {
        assert!((w[0].x + w[0].width - w[1].x).abs() < 0.01);
    }
    assert!(!l.lines[0].rtl);
}

#[test]
fn a_right_to_left_paragraph_starts_at_the_right() {
    // "abc" inside Hebrew: the Hebrew words swap sides, "abc" keeps its order
    let text = "אב abc גד";
    let l = lay_with(text, &LayoutOptions { direction: Direction::Auto, max_width: Some(300.0), ..Default::default() });
    assert!(l.lines[0].rtl);
    // text order: alef0 bet2 ' '4 a5 b6 c7 ' '8 gimel9 dalet11, end 13
    assert_eq!(visual_clusters(&l), [13, 11, 9, 8, 5, 6, 7, 4, 2, 0]);
    // Start is the right side: the text ends at the wrap width
    let last = l.runs.last().unwrap();
    assert!((last.x + last.width - 300.0).abs() < 0.01);
    assert!((l.lines[0].x + l.lines[0].width - 300.0).abs() < 0.01);
    // `Left` keeps it at the left, `End` too in a right-to-left paragraph
    for align in [TextAlign::Left, TextAlign::End] {
        let l = lay_with(text, &LayoutOptions { direction: Direction::Rtl, max_width: Some(300.0), align, ..Default::default() });
        assert_eq!(l.lines[0].x, 0.0, "{align:?}");
    }
    // an English paragraph in a right-to-left box: letters in order, the dot on the left
    let l = rtl("abc.");
    assert_eq!(visual_clusters(&l), [4, 3, 0, 1, 2]);
}

#[test]
fn trailing_spaces_hang_past_the_start_of_the_line() {
    let l = rtl("אב  ");
    let line = &l.lines[0];
    let plain = rtl("אב");
    assert!((line.width - plain.lines[0].width).abs() < 0.01, "spaces do not count");
    // the end of the line (the caret after the spaces) is left of the text
    assert!(l.caret(6).0 < line.x);
    assert!((l.caret(0).0 - (line.x + line.width)).abs() < 0.01);
}

#[test]
fn arabic_letters_join() {
    // beh alone, and beh beh beh: first, middle and last forms
    let alone = glyph_at(&lay("ب"), 0);
    let l = lay("ببب");
    let (first, middle, last) = (glyph_at(&l, 0), glyph_at(&l, 2), glyph_at(&l, 4));
    let all = [alone, first, middle, last];
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            assert_ne!(a, b, "four different forms: {all:?}");
        }
    }
    // the first letter is the rightmost
    assert_eq!(visual_clusters(&l), [6, 4, 2, 0]);
    // alef joins only the letter before it: beh alef beh = first, last, alone
    let l = lay("باب");
    assert_eq!(glyph_at(&l, 0), first);
    assert_eq!(glyph_at(&l, 4), alone);
    // a space, and a zero width non-joiner, end the joining
    assert_eq!(glyph_at(&lay("ب ب"), 0), alone);
    let l = lay("ب\u{200C}ب");
    assert_eq!((glyph_at(&l, 0), glyph_at(&l, 5)), (alone, alone));
    // a zero width joiner makes it join
    assert_eq!(glyph_at(&lay("ب\u{200D}"), 0), first);
    // marks do not break the joining
    let l = lay("بَب");
    assert_eq!((glyph_at(&l, 0), glyph_at(&l, 4)), (first, last));
}

#[test]
fn lam_alef_is_one_glyph() {
    let (fc, _, arabic, _) = coll();
    let f = fc.get(arabic).unwrap();
    let (lam, alef) = (f.glyph_id('ل').unwrap(), f.glyph_id('ا').unwrap());
    let l = lay("لا");
    // one glyph that is neither letter, as wide as the layout; the other
    // character keeps a caret place without a drawing
    let drawn: Vec<_> = l.glyphs.iter().filter(|g| g.font == arabic).collect();
    assert_eq!(drawn.len(), 1, "{:?}", l.glyphs);
    assert!(drawn[0].glyph != lam && drawn[0].glyph != alef);
    assert_eq!(drawn[0].x, 0.0);
    assert_eq!(visual_clusters(&l), [4, 2, 0]);
    // the caret inside the ligature is in its middle
    let (x0, x1, x2) = (l.caret(0).0, l.caret(2).0, l.caret(4).0);
    assert!((x0 - l.width).abs() < 0.01 && x2 == 0.0, "{x0} {x1} {x2}");
    assert!((x1 - l.width / 2.0).abs() < 0.01);
    // after a joining letter the ligature takes its joined form
    let joined = lay("بلا");
    let lig = joined.glyphs.iter().find(|g| g.cluster == 4).unwrap();
    assert!(lig.glyph != drawn[0].glyph && lig.glyph != lam && lig.glyph != alef);
}

#[test]
fn marks_sit_on_their_base() {
    let (fc, _, arabic, hebrew) = coll();
    // Hebrew: bet with qamats (below)
    let l = lay("בָ");
    let base = l.glyphs.iter().find(|g| g.glyph == fc.get(hebrew).unwrap().glyph_id('ב').unwrap()).unwrap();
    let mark = l.glyphs.iter().find(|g| g.glyph == fc.get(hebrew).unwrap().glyph_id('\u{5B8}').unwrap()).unwrap();
    let alone = lay("ב");
    assert_eq!(mark.cluster, base.cluster);
    assert!((l.width - alone.width).abs() < 0.01, "a mark takes no room");
    assert!(mark.x > base.x && mark.x < base.x + l.width, "inside its base: {} in {}..{}", mark.x, base.x, base.x + l.width);
    // Arabic: fatha above, kasra below
    let above = lay("بَ");
    let below = lay("بِ");
    let y = |l: &TextLayout, ch: char| {
        let id = fc.get(arabic).unwrap().glyph_id(ch).unwrap();
        let g = l.glyphs.iter().find(|g| g.glyph == id).unwrap();
        g.y - l.lines[0].baseline
    };
    assert!(y(&above, '\u{64E}') <= y(&below, '\u{650}'), "y grows downwards");
    // shadda then fatha: the second mark stands on the first (mark to mark)
    let two = lay("\u{628}\u{651}\u{64E}");
    assert!(y(&two, '\u{64E}') < y(&above, '\u{64E}'), "{} {}", y(&two, '\u{64E}'), y(&above, '\u{64E}'));
    // a mark on a ligature
    let lig = lay("لاَ");
    assert!((lig.width - lay("لا").width).abs() < 0.01);
}

#[test]
fn brackets_are_mirrored() {
    let (fc, sans, ..) = coll();
    let f = fc.get(sans).unwrap();
    let (open, close) = (f.glyph_id('(').unwrap(), f.glyph_id(')').unwrap());
    // "(alef)" right to left: the first character is drawn at the right, as ")"
    let l = rtl("(א)");
    assert_eq!(visual_clusters(&l), [4, 3, 1, 0]);
    assert_eq!(glyph_at(&l, 0), close);
    assert_eq!(glyph_at(&l, 3), open);
    // left to right: as typed
    let l = lay("(a)");
    assert_eq!((glyph_at(&l, 0), glyph_at(&l, 2)), (open, close));
}

#[test]
fn override_and_auto() {
    // every character runs right to left
    let l = lay_with("abc", &LayoutOptions { direction: Direction::Rtl, bidi_override: true, ..Default::default() });
    assert_eq!(visual_clusters(&l), [3, 2, 1, 0]);
    // left-to-right override of Hebrew: text order
    let l = lay_with("אבג", &LayoutOptions { bidi_override: true, ..Default::default() });
    assert!(!l.lines[0].rtl);
    assert_eq!(visual_clusters(&l), [0, 2, 4, 6]);
    // auto: each paragraph from its first strong character
    let l = lay_with("abc\nאבג\n123", &LayoutOptions { direction: Direction::Auto, ..Default::default() });
    let dirs: Vec<bool> = l.lines.iter().map(|ln| ln.rtl).collect();
    assert_eq!(dirs, [false, true, false]);
}

#[test]
fn carets_follow_the_text() {
    let l = lay("abc אבג def");
    let x = |o: usize| l.caret(o).0;
    // left to right, then the Hebrew letters from right to left
    assert!(x(0) < x(1) && x(1) < x(3));
    assert!(x(6) > x(8), "bet is right of gimel");
    // at the start of the Hebrew word the caret is where English would
    // go on: after the space, at the left end of the Hebrew run
    let run = l.runs[1];
    assert!((x(4) - run.x).abs() < 0.01);
    // inside the word carets are on the right of their letter
    assert!(x(6) < run.x + run.width && x(6) > x(8));
    // after the word: the leading edge of the space, right of the run
    assert!((x(10) - (run.x + run.width)).abs() < 0.01);
    assert!(x(11) > x(10) && x(14) > x(13));
}

#[test]
fn hit_testing_finds_the_text_offset() {
    let l = lay("abc אבג def");
    let run = l.runs[1];
    let y = 5.0;
    // The edges of the Hebrew run: the offset whose caret is drawn there.
    // At its right edge that is the offset after the word (English typed
    // there goes on to the right), at its left edge the one before it.
    assert_eq!(l.hit_test(run.x + run.width - 1.0, y), 10);
    assert_eq!(l.hit_test(run.x + 1.0, y), 4);
    // in the middle of bet, right half: before bet; left half: after bet
    let (bet_right, bet_left) = (l.caret(6).0, l.caret(8).0);
    assert_eq!(l.hit_test(bet_right - 1.0, y), 6);
    assert_eq!(l.hit_test(bet_left + 1.0, y), 8);
    // far left and far right
    assert_eq!(l.hit_test(-50.0, y), 0);
    assert_eq!(l.hit_test(1000.0, y), 14);
    // a right-to-left paragraph: far right is its start, far left its end
    let l = rtl("אבג");
    assert_eq!(l.hit_test(1000.0, y), 0);
    assert_eq!(l.hit_test(-50.0, y), 6);
    // every caret place can be hit again
    for text in ["abc אבג def", "אב abc גד", "سلام world لا"] {
        for options in [LayoutOptions::default(), LayoutOptions { direction: Direction::Rtl, ..Default::default() }] {
            let l = lay_with(text, &options);
            for (o, _) in text.char_indices().chain([(text.len(), ' ')]) {
                let (cx, top, h) = l.caret(o);
                let back = l.hit_test(cx, top + h / 2.0);
                assert_eq!(l.caret(back).0, cx, "{text:?} offset {o} -> {back}");
            }
        }
    }
}

#[test]
fn a_selection_across_directions_is_several_pieces() {
    let l = lay("abc אבג def");
    let pieces = |from: usize, to: usize| {
        let mut v = Vec::new();
        l.line_range(0, from, to, &mut |a, b| v.push((a, b)));
        v
    };
    let run = l.runs[1];
    // inside one run: one piece
    assert_eq!(pieces(0, 2).len(), 1);
    let p = pieces(4, 8);
    assert_eq!(p.len(), 1);
    assert!((p[0].1 - (run.x + run.width)).abs() < 0.01, "alef and bet are the right part of the run");
    assert!(p[0].0 > run.x);
    // "c", the space and alef: two pieces that do not touch
    let p = pieces(2, 6);
    assert_eq!(p.len(), 2);
    assert!(p[0].1 < p[1].0);
    // everything: the pieces cover the line
    let total: f32 = pieces(0, 14).iter().map(|(a, b)| b - a).sum();
    assert!((total - l.width).abs() < 0.01);
    // left-to-right text: one piece from caret to caret
    let plain = lay("hello");
    let mut v = Vec::new();
    plain.line_range(0, 1, 3, &mut |a, b| v.push((a, b)));
    assert_eq!(v, [(plain.caret(1).0, plain.caret(3).0)]);
}

#[test]
fn wrapped_lines_are_ordered_one_by_one() {
    let text = "אבג דהו זחט יכל";
    let one = rtl(text);
    let l = lay_with(text, &LayoutOptions { direction: Direction::Rtl, max_width: Some(one.width * 0.6), ..Default::default() });
    assert_eq!(l.lines.len(), 2);
    // the first words are on the first line, each line from right to left
    assert_eq!(l.lines[0].start, 0);
    for (i, line) in l.lines.iter().enumerate() {
        let gl = &l.glyphs[line.glyph_start..line.glyph_end];
        assert!(gl.windows(2).all(|w| w[0].cluster > w[1].cluster), "line {i}");
        assert!(l.line_runs(i).iter().all(|r| r.line == i));
    }
    // the end of a wrapped line: the caret goes to the next line, a hit
    // past the end says so
    let end = l.lines[0].end;
    assert_eq!(l.caret(end).1, l.lines[1].top);
    assert_eq!(l.hit(-50.0, 5.0), (end, true));
    assert!(l.hit_test(-50.0, 5.0) < end);
}
