//! The caches stay bounded and keep what is used: the text cache with its
//! byte budget, and the process-wide style tables under an animation that
//! makes a new value in every frame.

use crate::frame::TextCache;
use crate::*;
use rf_core::style::TextStyle;
use rf_text::TextLayout;
use std::sync::Arc;

#[test]
fn the_text_cache_keeps_to_its_budget_and_keeps_the_text_in_use() {
    let ui = Ui::new();
    let set = ui.font_set().expect("default fonts");
    let fonts = ui.fonts();
    let style = TextStyle::ROOT;
    let mut cache = TextCache::default();
    let budget = 64 << 10;
    cache.set_budget(budget);
    let hot = cache.plain(fonts, &set, "A label that shows all the time", &style, None);
    let mut biggest = 0;
    for i in 0..20_000 {
        let before = cache.counts().1;
        cache.plain(fonts, &set, &format!("a text that shows once: {i}"), &style, None);
        biggest = biggest.max(cache.counts().1.saturating_sub(before));
        // the label is used in every frame: it stays, it is not laid out again
        let again = cache.plain(fonts, &set, "A label that shows all the time", &style, None);
        assert!(Arc::ptr_eq(&hot, &again), "the label was laid out again at {i}");
        let (_, bytes, _) = cache.counts();
        assert!(bytes <= 2 * budget + 2 * biggest, "{bytes} bytes at {i}");
    }
    let (entries, _, evicted) = cache.counts();
    assert!(evicted > 10_000, "old text goes: {evicted} dropped");
    assert!(entries > 10 && entries < 2_000, "{entries} entries");
}

#[test]
fn a_full_text_cache_still_gives_the_same_layouts() {
    let ui = Ui::new();
    let set = ui.font_set().expect("default fonts");
    let fonts = ui.fonts();
    let style = TextStyle::ROOT;
    let mut small = TextCache::default();
    small.set_budget(4 << 10);
    let mut big = TextCache::default();
    for round in 0..3 {
        for i in 0..300 {
            let text = format!("word {i} and some more words {}", i % 7);
            let wrap = Some(40.0 + (i % 5) as f32 * 30.0);
            let a = small.plain(fonts, &set, &text, &style, wrap);
            let b = big.plain(fonts, &set, &text, &style, wrap);
            assert_eq!((a.width, a.height, a.lines.len()), (b.width, b.height, b.lines.len()), "{text} in round {round}");
        }
    }
}

/// A short label that is first asked for with a width (a label in a
/// column) and fits: one entry, the same layout as without a width, and
/// no shaped form kept. A short text that does not fit is wrapped as before.
#[test]
fn a_short_text_that_fits_its_width_is_kept_once() {
    let ui = Ui::new();
    let set = ui.font_set().expect("default fonts");
    let fonts = ui.fonts();
    let style = TextStyle::ROOT;
    let mut cache = TextCache::default();
    let wide = cache.plain(fonts, &set, "Row number 12", &style, Some(400.0));
    assert_eq!(cache.counts().0, 1, "one entry for a label that fits");
    let free = cache.plain(fonts, &set, "Row number 12", &style, None);
    assert!(Arc::ptr_eq(&wide, &free), "the layout with a width is the one without");
    let other = cache.plain(fonts, &set, "Row number 12", &style, Some(300.0));
    assert!(Arc::ptr_eq(&wide, &other));
    assert_eq!(cache.counts().0, 1);
    // it gives what a cache gives that wraps it from its shaped form
    let mut plain = TextCache::default();
    let long = "a text of more than sixty four bytes, which keeps its shaped form from the first layout on";
    plain.plain(fonts, &set, long, &style, Some(400.0));
    assert_eq!(plain.counts().0, 2, "a long text: its shaped form and its layout");
    // a short text that does not fit wraps
    let narrow = cache.plain(fonts, &set, "Row number 12", &style, Some(30.0));
    assert!(narrow.lines.len() > 1 && narrow.width <= 30.0 + free.width / 2.0, "{} lines, {} wide", narrow.lines.len(), narrow.width);
    let mut fresh = TextCache::default();
    fresh.set_budget(0);
    let again = fresh.plain(fonts, &set, "Row number 12", &style, Some(30.0));
    assert_eq!(*narrow, *again);
}

/// The text styles of nodes with these CSS texts (the rare values of a
/// text style come from the cascade).
fn text_styles(ui: &mut Ui, css: &[&str]) -> Vec<TextStyle> {
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    ui.set_root(root).unwrap();
    let nodes: Vec<NodeId> = css.iter().map(|c| ui.add_text(root, "x", c).unwrap()).collect();
    ui.update(400.0, 300.0);
    nodes.iter().map(|&n| ui.layout(n).unwrap().style.text).collect()
}

/// Every layout the cache gives is the layout made from nothing for the
/// same text, style and widths: also when it comes from shaped text that
/// is kept, from a line that is moved, or from a cut line. Random texts
/// (Latin, right to left, marks, emoji, line breaks), styles and widths,
/// asked in a random order, with a small budget in every second case.
/// `RF_SEED` and `RF_CASES` run other cases.
#[test]
fn layouts_from_the_cache_are_the_layouts_made_from_nothing() {
    use crate::frame::{Piece, Widths, text_layout};
    use std::borrow::Cow;
    let mut ui = Ui::new();
    let styles = text_styles(
        &mut ui,
        &[
            "",
            "text-align: center",
            "text-align: right",
            "text-align: justify",
            "text-align: end; direction: rtl",
            "direction: rtl",
            "unicode-bidi: plaintext",
            "white-space: nowrap; text-align: center",
            "text-wrap: balance; text-align: center",
            "line-clamp: 2",
            "text-indent: 14",
            "text-indent: 10%",
            "word-break: break-all",
            "overflow-wrap: normal; hyphens: none",
            "font-feature-settings: 'liga' 0, 'tnum' 1; letter-spacing: 1",
            "font-size: 19; font-weight: bold; line-height: 1.6",
        ],
    );
    let set = ui.font_set().expect("default fonts");
    let fonts = ui.fonts();
    const WORDS: &[&str] = &["word ", "office ", "a", " ", "\n", "long\u{AD}word\u{AD}with\u{AD}soft\u{AD}hyphens ", "12 345.6 ", "AV To. ", "\u{5E9}\u{5DC}\u{5D5}\u{5DD} ", "\u{645}\u{631}\u{62D}\u{628}\u{627} ", "e\u{301}", "\u{4E2D}\u{6587}\u{5B57}"];
    let mut r = rf_util::Rng::new(rf_util::env::number("RF_SEED").unwrap_or(0x7E87_CAC8_E000_0001));
    let cases: u64 = rf_util::env::number("RF_CASES").unwrap_or(600);
    let (mut derived, mut cuts) = (0, 0);
    for case in 0..cases {
        let mut cache = TextCache::default();
        if case % 2 == 1 {
            cache.set_budget(2 << 10);
        }
        // a few texts, asked for again and again with other widths
        let texts: Vec<(Vec<String>, TextStyle, Vec<TextStyle>)> = (0..1 + r.below(4))
            .map(|_| {
                let para = *r.pick(&styles);
                let parts: Vec<String> = (0..1 + r.below(2) * r.below(3)).map(|_| (0..r.below(16)).map(|_| if r.one_in(8) { r.unicode(2) } else { r.pick(WORDS).to_string() }).collect()).collect();
                // (the first piece is the node's own text; the others are spans with a style of their own)
                let span_styles = parts.iter().map(|_| if r.one_in(2) { para } else { *r.pick(&styles) }).collect();
                (parts, para, span_styles)
            })
            .collect();
        for step in 0..30 {
            let (parts, para, span_styles) = r.pick(&texts);
            let pieces: Vec<Piece> = parts.iter().zip(span_styles).enumerate().map(|(i, (t, st))| Piece { text: Cow::Borrowed(t.as_str()), style: if i == 0 { TextStyle { rise: 0.0, ..*para } } else { *st }, node: NodeId::NULL }).collect();
            let len: usize = parts.iter().map(String::len).sum();
            let boxes: Vec<rf_text::InlineBox> = if r.one_in(6) { vec![rf_text::InlineBox { offset: if r.one_in(2) { 0 } else { len + 1 }, width: 24.0, height: 18.0, align: rf_text::InlineAlign::Baseline(14.0), kind: rf_text::InlineKind::Atomic }] } else { Vec::new() };
            let width = *r.pick(&[1.0, 40.0, 75.5, 120.0, 260.0, 900.0]);
            let w = match r.below(4) {
                0 => Widths::default(),
                1 => Widths { wrap: None, align: Some(width) },
                _ => Widths { wrap: Some(width), align: None },
            };
            let before = cache.stats();
            let got = cache.layout(fonts, &set, &pieces, &boxes, para, w);
            // (text that starts at the left is not aligned in a width: the cache leaves that width out)
            let asked = if crate::frame::needs_width(para) { w } else { Widths { align: None, ..w } };
            let fresh = text_layout(fonts, &set, &pieces, &boxes, para, asked);
            let same = |a: &TextLayout, b: &TextLayout| {
                let bits = |t: &TextLayout| t.glyphs.iter().flat_map(|g| [g.x.to_bits(), g.y.to_bits()]).chain(t.lines.iter().flat_map(|l| [l.x.to_bits(), l.width.to_bits(), l.top.to_bits()])).collect::<Vec<u32>>();
                a == b && bits(a) == bits(b)
            };
            // Start-aligned text that fits its wrap width shares the layout
            // made without one: the same lines and glyphs.
            let shared = w.wrap.is_some() && got.lines.len() == fresh.lines.len() && got.glyphs == fresh.glyphs && got.lines == fresh.lines;
            assert!(same(&got, &fresh) || shared, "case {case}, step {step}: {parts:?} for {w:?}:\n cache {got:?}\n fresh {fresh:?}");
            derived += (cache.stats().derived > before.derived) as usize;
            // cut to a width with an ellipsis
            if w.wrap.is_none() {
                let cut_at = *r.pick(&[10.0, 33.0, 80.0, 150.0]);
                let cut = cache.ellipsized(fonts, &set, &pieces, &boxes, para, w, &got, cut_at);
                let want = got.ellipsize(fonts, cut_at);
                assert_eq!(cut.is_some(), want.is_some(), "case {case}, step {step}: {parts:?} cut at {cut_at}");
                if let (Some(cut), Some(want)) = (&cut, &want) {
                    assert!(same(cut, want), "case {case}, step {step}: {parts:?} cut at {cut_at}");
                    let again = cache.ellipsized(fonts, &set, &pieces, &boxes, para, w, &got, cut_at).expect("cut before");
                    assert!(case % 2 == 1 || Arc::ptr_eq(cut, &again), "the cut line is kept");
                    cuts += 1;
                }
            }
        }
    }
    assert!(derived > 2 * cases as usize && cuts > cases as usize / 2, "{derived} layouts from shaped text, {cuts} cut lines");
}

/// Text is shaped once: a new width breaks the lines of the shaped text
/// again, a line aligned in another width is moved, a line that is cut is
/// kept. The counters of the cache say so.
#[test]
fn text_is_shaped_once_for_every_width() {
    use crate::frame::{Piece, Widths};
    use std::borrow::Cow;
    let mut ui = Ui::new();
    let styles = text_styles(&mut ui, &["", "text-align: center; white-space: nowrap", "white-space: nowrap"]);
    let (set, fonts) = (ui.font_set().expect("default fonts"), ui.fonts());
    let mut cache = TextCache::default();
    let piece = |text: &'static str, style: &TextStyle| [Piece { text: Cow::Borrowed(text), style: *style, node: NodeId::NULL }];

    // a paragraph: measured without a width, then wrapped at many widths
    let text = "A paragraph of some length that wraps in every box it is put in, whatever the width of that box is.";
    let p = piece(text, &styles[0]);
    cache.layout(fonts, &set, &p, &[], &styles[0], Widths::default());
    for width in 0..200 {
        let tl = cache.layout(fonts, &set, &p, &[], &styles[0], Widths { wrap: Some(120.0 + width as f32), align: None });
        assert!(tl.lines.len() > 1);
    }
    let s = cache.stats();
    assert_eq!((s.shaped, s.derived), (1, 200), "one shaping; every wrapped layout is broken from it");

    // a centered label: measured, then aligned in a box that changes its width
    let p = piece("Save changes", &styles[1]);
    cache.layout(fonts, &set, &p, &[], &styles[1], Widths::default());
    for width in 0..200 {
        cache.layout(fonts, &set, &p, &[], &styles[1], Widths { wrap: None, align: Some(100.0 + width as f32) });
    }
    let s = cache.stats();
    assert_eq!((s.shaped, s.derived), (2, 400), "the label is shaped once and moved");

    // a tagline that is cut: the cut line is made once for a width
    let p = piece("A tagline that is too long for its box", &styles[2]);
    let tl = cache.layout(fonts, &set, &p, &[], &styles[2], Widths { wrap: None, align: Some(90.0) });
    let cut = cache.ellipsized(fonts, &set, &p, &[], &styles[2], Widths { wrap: None, align: Some(90.0) }, &tl, 90.0).expect("cut");
    let s = cache.stats();
    for _ in 0..50 {
        let again = cache.ellipsized(fonts, &set, &p, &[], &styles[2], Widths { wrap: None, align: Some(90.0) }, &tl, 90.0).expect("cut");
        assert!(Arc::ptr_eq(&cut, &again));
    }
    assert_eq!((cache.stats().shaped, cache.stats().derived), (s.shaped, s.derived), "nothing is made again");
    assert_eq!(s.shaped, 3);
    assert!(cache.stats().hits >= 50);

    // the same text again, after a lot of other text: still not shaped
    // (the entries in use stay in the cache; its bytes stay under the budget)
    cache.set_budget(32 << 10);
    let hot = piece(text, &styles[0]);
    let before = cache.stats().shaped;
    for i in 0..5_000 {
        let other = format!("some other text that shows once: {i}");
        let p = [Piece { text: Cow::Owned(other), style: styles[0], node: NodeId::NULL }];
        cache.layout(fonts, &set, &p, &[], &styles[0], Widths::default());
        cache.layout(fonts, &set, &hot, &[], &styles[0], Widths { wrap: Some(150.0), align: None });
    }
    let s = cache.stats();
    assert_eq!(s.shaped - before, 5_000, "only the new texts are shaped");
    assert!(s.evicted > 3_000 && s.bytes < 80 << 10, "{s:?}");
}
