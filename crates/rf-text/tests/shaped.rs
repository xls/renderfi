//! Text shaped once and broken into lines many times ([`rf_text::shape`],
//! [`ShapedText::layout`]) must give the very layout that one call of
//! `layout_inline_features` gives, for every width and alignment: random
//! text (Latin, right to left, marks, emoji, soft hyphens, tabs, line
//! breaks), several spans, boxes in the text, every option.
//! `RF_SEED` and `RF_CASES` run other cases.

use rf_text::{Caps, Direction, Features, Font, FontCollection, InlineAlign, InlineBox, InlineKind, LayoutOptions, Span, TextAlign, TabSize, TextStyle, WordBreak, layout_inline_features, shape};
use rf_util::Rng;

fn font(path: &str) -> Font {
    let path = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

fn fonts() -> FontCollection {
    let mut fc = FontCollection::new();
    let sans = fc.add(font("../../assets/fonts/NotoSans-Regular.ttf"));
    let arabic = fc.add(font("tests/fonts/NotoSansArabicUI-subset.ttf"));
    let hebrew = fc.add(font("tests/fonts/NotoSansHebrew-subset.ttf"));
    fc.set_fallbacks(vec![sans, arabic, hebrew]);
    fc
}

const WORDS: &[&str] = &[
    "word ", "office ", "waffle", "fi", "a", " ", "  ", "\n", "\t", "long\u{AD}word\u{AD}with\u{AD}soft\u{AD}hyphens ", "12 345.6 ", "re-use ", "AV To. ", "\u{5E9}\u{5DC}\u{5D5}\u{5DD} ", "\u{645}\u{631}\u{62D}\u{628}\u{627} ", "e\u{301}", "\u{4E2D}\u{6587}\u{5B57}",
];

fn text(r: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..r.below(14) {
        if r.one_in(6) {
            s.push_str(&r.unicode(2));
        } else {
            s.push_str(r.pick(WORDS));
        }
    }
    s
}

#[test]
fn lines_of_shaped_text_are_the_lines_of_a_layout() {
    let fc = fonts();
    let mut r = Rng::new(rf_util::env::number("RF_SEED").unwrap_or(0x5AAD_ED7E_0715_0001));
    let cases: u64 = rf_util::env::number("RF_CASES").unwrap_or(1500);
    let (mut wrapped, mut mixed, mut aligned) = (0, 0, 0);
    for case in 0..cases {
        let texts: Vec<String> = (0..1 + r.below(3)).map(|_| text(&mut r)).collect();
        let spans: Vec<Span> = texts
            .iter()
            .map(|t| Span {
                text: t,
                style: TextStyle {
                    size: *r.pick(&[11.0, 14.0, 20.5]),
                    line_height: *r.pick(&[1.2, 1.5]),
                    letter_spacing: *r.pick(&[0.0, 0.0, 0.0, 1.5]),
                    rise: *r.pick(&[0.0, 0.0, 0.0, 4.0]),
                    tabular: r.one_in(5),
                    word_spacing: *r.pick(&[0.0, 0.0, 2.0]),
                    caps: *r.pick(&[Caps::Normal, Caps::Normal, Caps::Normal, Caps::SmallCaps, Caps::AllSmallCaps, Caps::Unicase]),
                    kerning: !r.one_in(4),
                    ..TextStyle::default()
                },
            })
            .collect();
        let len: usize = texts.iter().map(String::len).sum();
        let mut offsets: Vec<usize> = (0..r.below(3) * r.below(2)).map(|_| r.below(len + 2)).collect();
        offsets.sort_unstable();
        // (a box sits before a character, not inside one)
        let all: String = texts.concat();
        let boxes: Vec<InlineBox> = offsets
            .into_iter()
            .map(|o| InlineBox { offset: if o >= all.len() { o } else { all.floor_char_boundary(o) }, width: 10.0 + r.below(40) as f32, height: 8.0 + r.below(30) as f32, align: *r.pick(&[InlineAlign::Baseline(12.0), InlineAlign::Top, InlineAlign::Bottom, InlineAlign::Middle]), kind: *r.pick(&[InlineKind::Lead, InlineKind::Trail, InlineKind::Atomic]) })
            .collect();
        let base = LayoutOptions {
            direction: *r.pick(&[Direction::Ltr, Direction::Ltr, Direction::Rtl, Direction::Auto]),
            bidi_override: r.one_in(12),
            word_break: *r.pick(&[WordBreak::Normal, WordBreak::Normal, WordBreak::BreakAll, WordBreak::KeepAll]),
            keep_words: r.one_in(5),
            break_spaces: r.one_in(8),
            keep_end_spaces: r.one_in(8),
            no_hyphens: r.one_in(6),
            tab_size: *r.pick(&[TabSize::Spaces(8.0), TabSize::Spaces(2.0), TabSize::Px(33.0), TabSize::Spaces(0.0)]),
            ..LayoutOptions::default()
        };
        let mut features = Features::default();
        features.liga = !r.one_in(5);
        let shaped = shape(&fc, &spans, &boxes, &base, &features);
        for _ in 0..5 {
            let options = LayoutOptions {
                max_width: if r.one_in(3) { None } else { Some(*r.pick(&[1.0, 30.0, 60.0, 95.5, 140.0, 300.0, 1000.0])) },
                align: *r.pick(&[TextAlign::Start, TextAlign::Start, TextAlign::Center, TextAlign::End, TextAlign::Left, TextAlign::Right, TextAlign::Justify]),
                align_width: if r.one_in(2) { None } else { Some(200.0 + r.below(300) as f32) },
                indent: *r.pick(&[0.0, 0.0, 12.0, -5.0]),
                ..base
            };
            let (a, b) = (shaped.layout(&fc, &options), layout_inline_features(&fc, &spans, &boxes, &options, &features));
            assert!(a == b, "case {case}: {texts:?} with {options:?}:\nshaped {a:?}\n layout {b:?}");
            // (every number the same, also the sign of a zero)
            let bits = |t: &rf_text::TextLayout| t.glyphs.iter().flat_map(|g| [g.x.to_bits(), g.y.to_bits()]).chain(t.lines.iter().flat_map(|l| [l.x.to_bits(), l.width.to_bits(), l.top.to_bits(), l.height.to_bits(), l.baseline.to_bits()])).collect::<Vec<u32>>();
            assert_eq!(bits(&a), bits(&b), "case {case}: {texts:?} with {options:?}");
            // one line that is not wrapped: aligned from the layout made with no width
            if options.max_width.is_none() && a.lines.len() == 1 {
                let free = layout_inline_features(&fc, &spans, &boxes, &LayoutOptions { align_width: None, ..options }, &features);
                // (`None`: a line with a negative indent that is narrower than nothing)
                if let Some(moved) = free.aligned(options.align, options.align_width.unwrap_or(free.width)) {
                    assert!(moved == a, "case {case}: {texts:?} with {options:?}:\naligned {moved:?}\n layout {a:?}");
                    assert_eq!(bits(&moved), bits(&a), "case {case}: {texts:?} with {options:?}");
                    aligned += 1;
                }
            }
            wrapped += (a.lines.len() > 1) as usize;
            mixed += (!a.runs.is_empty()) as usize;
        }
        assert!(shaped.heap_bytes() >= len);
    }
    assert!(wrapped > cases as usize && mixed > cases as usize / 2 && aligned > cases as usize / 4, "{wrapped} layouts with more than one line, {mixed} with right-to-left parts, {aligned} aligned from one line");
}
