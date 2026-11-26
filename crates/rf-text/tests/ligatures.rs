//! GSUB ligatures in layout. Noto Sans has a 'liga' lookup (type 4, IgnoreMarks)
//! with ff, fi, fl, ffi and ffl; glyph ids checked with a Python reader.

mod common;
use common::*;
use rf_text::*;

const EPS: f32 = 1e-3;
const FF: GlyphId = GlyphId(1653);
const FI: GlyphId = GlyphId(1654);
const FL: GlyphId = GlyphId(1655);
const FFI: GlyphId = GlyphId(1656);
const FFL: GlyphId = GlyphId(1657);

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    fc.add(regular());
    fc
}

fn style() -> TextStyle {
    TextStyle { size: 20.0, ..TextStyle::default() }
}

fn lay(fc: &FontCollection, text: &str, max_width: Option<f32>, align: TextAlign, feats: &Features) -> TextLayout {
    layout_with_features(fc, &[Span { text, style: style() }], &LayoutOptions { max_width, align, align_width: None, ..Default::default() }, feats)
}

#[test]
fn office_fly_ligatures() {
    let fc = coll();
    let f = regular();
    let text = "office fly";
    let l = layout(&fc, &[Span { text, style: style() }], &LayoutOptions::default());
    assert_eq!(l, lay(&fc, text, None, TextAlign::Start, &Features::default()));
    // One glyph per character plus the terminator, as before.
    assert_eq!(l.glyphs.len(), text.len() + 1);
    let clusters: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    assert_eq!(clusters, (0..=text.len()).collect::<Vec<_>>());
    let space = f.glyph_id(' ').unwrap();
    assert_eq!(l.glyphs[1].glyph, FFI);
    assert_eq!(l.glyphs[2].glyph, space); // continuation
    assert_eq!(l.glyphs[3].glyph, space);
    assert_eq!(l.glyphs[7].glyph, FL);
    assert_eq!(l.glyphs[8].glyph, space);
    assert_eq!(l.glyphs[9].glyph, f.glyph_id('y').unwrap());
    // Continuations split the ligature advance evenly.
    let s = 20.0 / 1000.0;
    let ffi = f.advance(FFI) * s;
    let x1 = l.glyphs[1].x;
    assert!((l.glyphs[2].x - (x1 + ffi / 3.0)).abs() < EPS);
    assert!((l.glyphs[3].x - (x1 + 2.0 * ffi / 3.0)).abs() < EPS);
    let c = f.glyph_id('c').unwrap();
    assert!((l.glyphs[4].x - (x1 + ffi + f.kerning(FFI, c) * s)).abs() < EPS);

    // Ligatures off: plain 'f' glyphs and a wider line.
    let n = lay(&fc, text, None, TextAlign::Start, &Features::NONE);
    let fg = f.glyph_id('f').unwrap();
    assert_eq!((n.glyphs[1].glyph, n.glyphs[2].glyph), (fg, fg));
    assert_eq!(n.glyphs[3].glyph, f.glyph_id('i').unwrap());
    assert!(n.width > l.width);
    let mut only_liga = Features::NONE;
    only_liga.liga = true;
    assert_eq!(lay(&fc, text, None, TextAlign::Start, &only_liga), l);
}

#[test]
fn all_f_ligatures() {
    let fc = coll();
    let l = lay(&fc, "ff fi fl ffi ffl fff", None, TextAlign::Start, &Features::default());
    let g = |i: usize| l.glyphs[i].glyph;
    assert_eq!(g(0), FF);
    assert_eq!(g(3), FI);
    assert_eq!(g(6), FL);
    assert_eq!(g(9), FFI);
    assert_eq!(g(13), FFL);
    // "fff": longest match first at each position: ff + f.
    assert_eq!(g(17), FF);
    assert_eq!(g(19), regular().glyph_id('f').unwrap());
}

#[test]
fn ligatures_stop_at_spans_controls_marks_and_spacing() {
    let fc = coll();
    let f = regular();
    let fg = f.glyph_id('f').unwrap();
    // Span boundary between the two f's of "office".
    let spans = [Span { text: "of", style: style() }, Span { text: "fice", style: style() }];
    let l = layout(&fc, &spans, &LayoutOptions::default());
    assert_eq!(l.glyphs[1].glyph, fg);
    assert_eq!(l.glyphs[2].glyph, FI);
    // Zero-width non-joiner blocks the ligature.
    let l = lay(&fc, "f\u{200C}i", None, TextAlign::Start, &Features::default());
    assert_eq!(l.glyphs[0].glyph, fg);
    // A combining mark between f and i.
    let l = lay(&fc, "f\u{301}i", None, TextAlign::Start, &Features::default());
    assert_eq!(l.glyphs[0].glyph, fg);
    // Letter spacing turns ligatures off.
    let st = TextStyle { letter_spacing: 1.0, ..style() };
    let l = layout(&fc, &[Span { text: "fi", style: st }], &LayoutOptions::default());
    assert_eq!(l.glyphs[0].glyph, fg);
    // A break opportunity (after a hyphen) is never inside a ligature: "f-f" has none.
    let l = lay(&fc, "if-fi", None, TextAlign::Start, &Features::default());
    assert_eq!(l.glyphs[3].glyph, FI);
}

#[test]
fn kerning_applies_around_ligatures() {
    let fc = coll();
    let f = regular();
    let s = 20.0 / 1000.0;
    let ligs = [("ff", FF), ("fi", FI), ("fl", FL), ("ffi", FFI), ("ffl", FFL)];
    let chars = || (0x21u32..0x250).filter_map(char::from_u32).filter(|c| c.is_alphanumeric() || c.is_ascii_punctuation());
    let (mut after, mut before) = (0, 0);
    for (txt, lig) in ligs {
        for c in chars() {
            let Some(g) = f.glyph_id(c) else { continue };
            // Ligature, then c: the pair (ligature, c) kerns.
            let k = f.kerning(lig, g);
            if k != 0.0 && !txt.ends_with(c) {
                let text = format!("{txt}{c}");
                let l = lay(&fc, &text, None, TextAlign::Start, &Features::default());
                assert_eq!(l.glyphs[0].glyph, lig);
                let n = txt.len();
                assert!((l.glyphs[n].x - (f.advance(lig) + k) * s).abs() < EPS, "{text}");
                after += 1;
            }
            // c, then ligature: the pair (c, ligature) kerns.
            let k = f.kerning(g, lig);
            if k != 0.0 && c != 'f' {
                let text = format!("{c}{txt}");
                let l = lay(&fc, &text, None, TextAlign::Start, &Features::default());
                assert_eq!(l.glyphs[1].glyph, lig, "{text}");
                assert!((l.glyphs[1].x - (f.advance(g) + k) * s).abs() < EPS, "{text}");
                before += 1;
            }
        }
    }
    // Noto Sans has e.g. ("ff", ")") = 40 and ("ơ", "fi") = 40.
    assert!(after > 0 && before > 0, "{after} {before}");
    // Ordinary pairs next to a ligature still kern: "AV" in "AVfi".
    let l = lay(&fc, "AVfi", None, TextAlign::Start, &Features::default());
    let (a, v) = (f.glyph_id('A').unwrap(), f.glyph_id('V').unwrap());
    assert!((l.glyphs[1].x - (f.advance(a) + f.kerning(a, v)) * s).abs() < EPS);
}

#[test]
fn caret_and_hit_test_round_trip_with_ligatures() {
    let fc = coll();
    let text = "office fly. Affluent shuffle: waffle baffling fiddly flow\nffi ffl\u{301} éfi\n";
    for feats in [Features::default(), Features::NONE] {
        for align in [TextAlign::Start, TextAlign::Center, TextAlign::End] {
            for mw in [None, Some(120.0), Some(57.0), Some(15.0)] {
                let l = lay(&fc, text, mw, align, &feats);
                // Lines never start inside a ligature.
                for line in &l.lines {
                    // A continuation glyph is the space glyph (3); a real space or
                    // line end is the only other way to get it at a line start.
                    if l.glyphs[line.glyph_start].glyph == GlyphId(3) {
                        assert!(text[line.start..].chars().next().is_none_or(char::is_whitespace));
                    }
                }
                let mut prev_x = f32::NEG_INFINITY;
                let mut prev_top = -1.0;
                for (off, _) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
                    if text[off..].starts_with('\u{301}') {
                        continue; // a mark joins its base: not a caret position
                    }
                    let (x, top, h) = l.caret(off);
                    assert!(h > 0.0);
                    if top == prev_top {
                        assert!(x > prev_x, "carets move right: offset {off}");
                    }
                    prev_x = x;
                    prev_top = top;
                    let hit = l.hit_test(x, top + h * 0.5);
                    assert_eq!(hit, off, "align {align:?} mw {mw:?} offset {off}");
                    assert_eq!(l.hit_test(x + 0.2, top + 1.0), off);
                }
            }
        }
    }
}

#[test]
fn narrow_wrapping_never_splits_a_ligature() {
    let fc = coll();
    let text = "affluffiffle";
    for mw in [1.0, 10.0, 15.0, 22.0, 30.0] {
        let l = lay(&fc, text, Some(mw), TextAlign::Start, &Features::default());
        for line in &l.lines {
            // A line never begins with a continuation (space) glyph.
            assert_ne!(l.glyphs[line.glyph_start].glyph, GlyphId(3), "mw {mw}");
        }
        assert!(l.lines.len() > 1);
        // All characters are still there, in order.
        let clusters: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
        assert_eq!(clusters, (0..=text.len()).collect::<Vec<_>>());
    }
}
