//! Bug hunt: fuzz tests and small repros for text layout, carets, hit
//! tests, segmentation and the font parser.
//! Tests marked `#[ignore = "bug: ..."]` fail because of a real bug.

use rf_text::*;

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

const PIECES: &[&str] = &[
    "a",
    "word ",
    " ",
    "  ",
    "\t",
    "\n",
    "\r\n",
    "\r",
    "\u{2028}",
    "\u{2029}",
    "\u{0301}",
    "e\u{0301}\u{0302}\u{0303}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
    "\u{1F1E9}\u{1F1EA}\u{1F1EB}",
    "\u{4E2D}\u{6587}",
    "\u{FE0F}",
    "\u{05D0}\u{05D1}\u{05D2} ",
    "\u{0627}\u{0644}\u{0633}\u{0644}\u{0627}\u{0645} ",
    "\u{0644}\u{0627}",
    "\u{202E}",
    "\u{202C}",
    "\u{2067}",
    "\u{2069}",
    "\u{200F}",
    "\u{200D}",
    "\u{200B}",
    "\u{00AD}",
    "\u{0}",
    "\u{D7FF}\u{E000}",
    "\u{FFFF}",
    "\u{10FFFF}",
    "(",
    ")",
    "123",
    "ffi",
    "-",
    "longwordwithoutanybreakatallinsideit",
    "\u{0E01}\u{0E33}",
    "\u{0915}\u{094D}\u{0937}",
];

fn text(r: &mut Rng, max: usize) -> String {
    let mut s = String::new();
    for _ in 0..r.below(max + 1) {
        s.push_str(r.pick(PIECES));
    }
    s
}

fn font(path: &str) -> Font {
    let path = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    let sans = fc.add(font("../../assets/fonts/NotoSans-Regular.ttf"));
    let arabic = fc.add(font("tests/fonts/NotoSansArabicUI-subset.ttf"));
    let hebrew = fc.add(font("tests/fonts/NotoSansHebrew-subset.ttf"));
    fc.set_fallbacks(vec![sans, arabic, hebrew]);
    fc
}

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

/// Run `f` for every seed; print the seeds that panic; fail when any did.
fn fuzz(seeds: std::ops::Range<u64>, f: impl Fn(u64) + std::panic::RefUnwindSafe) {
    let mut bad = Vec::new();
    for seed in seeds {
        if let Err(e) = std::panic::catch_unwind(|| f(seed)) {
            bad.push((seed, panic_text(e)));
        }
    }
    for (seed, msg) in bad.iter().take(30) {
        eprintln!("seed {seed}: {msg}");
    }
    assert!(bad.is_empty(), "{} seeds failed", bad.len());
}

// ---- segmentation -----------------------------------------------------------

#[test]
fn fuzz_grapheme_and_words() {
    fuzz(0..3000, |seed| {
        let mut r = Rng::new(seed);
        let t = text(&mut r, 12);
        let bounds: Vec<usize> = {
            let mut g = grapheme::graphemes(&t);
            let mut v = vec![0];
            while g.next().is_some() {
                v.push(g.offset());
            }
            v
        };
        for i in 0..=t.len() + 2 {
            let n = grapheme::next_boundary(&t, i);
            let p = grapheme::prev_boundary(&t, i);
            let f = grapheme::floor_boundary(&t, i);
            assert!(bounds.contains(&n) && bounds.contains(&p) && bounds.contains(&f), "{t:?} at {i}: {n} {p} {f} not in {bounds:?}");
            assert_eq!(grapheme::is_boundary(&t, i), bounds.contains(&i), "{t:?} is_boundary({i})");
            if i < t.len() {
                assert!(n > i, "{t:?} next_boundary({i}) = {n}");
            }
            if i > 0 && i <= t.len() {
                assert!(p < i, "{t:?} prev_boundary({i}) = {p}");
            }
        }
        // word moves from every cluster boundary stay on cluster boundaries
        for &i in &bounds {
            let a = words::prev_word(&t, i);
            let b = words::next_word(&t, i);
            let (wa, wb) = words::word_at(&t, i);
            for x in [a, b, wa, wb] {
                assert!(bounds.contains(&x), "{t:?} word move from {i} gave {x}");
            }
            assert!(a <= i && b >= i && wa <= i && wb >= i, "{t:?} at {i}: {a} {b} {wa} {wb}");
        }
    });
}

// ---- layout, carets, hit tests ---------------------------------------------

fn options(r: &mut Rng) -> LayoutOptions {
    LayoutOptions {
        max_width: *r.pick(&[None, None, Some(0.0), Some(-5.0), Some(f32::NAN), Some(f32::INFINITY), Some(1.0), Some(30.0), Some(100.0), Some(300.0), Some(1e-30), Some(f32::MAX)]),
        align: *r.pick(&[TextAlign::Start, TextAlign::Center, TextAlign::End, TextAlign::Left, TextAlign::Right, TextAlign::Justify]),
        align_width: *r.pick(&[None, None, Some(0.0), Some(50.0), Some(-1.0), Some(f32::NAN)]),
        direction: *r.pick(&[Direction::Auto, Direction::Ltr, Direction::Rtl]),
        bidi_override: r.below(8) == 0,
        indent: *r.pick(&[0.0, 0.0, 10.0, -10.0, 1000.0, f32::NAN]),
        word_break: *r.pick(&[WordBreak::Normal, WordBreak::BreakAll, WordBreak::KeepAll]),
        keep_words: r.below(4) == 0,
        break_spaces: r.below(4) == 0,
        keep_end_spaces: r.below(4) == 0,
        no_hyphens: r.below(4) == 0,
        tab_size: *r.pick(&[TabSize::Spaces(8.0), TabSize::Spaces(0.0), TabSize::Spaces(-3.0), TabSize::Spaces(f32::NAN), TabSize::Px(1e-30), TabSize::Px(f32::INFINITY), TabSize::Px(25.0), TabSize::Px(1e30)]),
        hyphenate: r.below(3) == 0,
        hyphen: *r.pick(&[['\0'; 4], ['=', '\0', '\0', '\0'], ['\u{2010}', '\u{2010}', '\u{2010}', '\u{2010}']]),
        line_break: *r.pick(&[LineBreak::Normal, LineBreak::Loose, LineBreak::Strict, LineBreak::Anywhere]),
        align_last: *r.pick(&[None, None, Some(TextAlign::Center), Some(TextAlign::Justify), Some(TextAlign::End)]),
        pretty: r.below(3) == 0,
        strut: if r.below(3) == 0 { Some(style(r, false)) } else { None },
        trim: TextBoxTrim { start: r.below(3) == 0, end: r.below(3) == 0, over: *r.pick(&[TrimOver::Text, TrimOver::Cap, TrimOver::Ex]), alphabetic: r.below(2) == 0 },
    }
}

fn style(r: &mut Rng, nasty: bool) -> TextStyle {
    let sizes: &[f32] = if nasty { &[0.0, -1.0, 14.0, 1e6, 1e30, f32::NAN, f32::INFINITY, 0.001] } else { &[10.0, 14.0, 20.0] };
    let spacing: &[f32] = if nasty { &[0.0, -1.0, -100.0, 5.0, f32::NAN, 1e30] } else { &[0.0, 0.0, 2.0, -1.0] };
    TextStyle {
        font: FontId(r.below(3) as u32),
        size: *r.pick(sizes),
        line_height: *r.pick(&[1.2, 0.0, 1.0, 3.0]),
        letter_spacing: *r.pick(spacing),
        tabular: r.below(4) == 0,
        word_spacing: *r.pick(spacing),
        rise: *r.pick(&[0.0, 0.0, 3.0, -3.0]),
        caps: *r.pick(&[Caps::Normal, Caps::Normal, Caps::SmallCaps, Caps::AllSmallCaps, Caps::PetiteCaps, Caps::AllPetiteCaps, Caps::Unicase, Caps::TitlingCaps]),
        kerning: r.below(4) != 0,
        ..TextStyle::default()
    }
}

/// Use every query of a layout. No value is checked: it must not panic.
fn poke(fc: &FontCollection, l: &TextLayout, len: usize) {
    for o in 0..=len + 2 {
        let _ = l.caret(o);
    }
    let ys: Vec<f32> = [-10.0, 0.0, f32::NAN, f32::INFINITY, l.height + 5.0].into_iter().chain(l.lines.iter().map(|ln| ln.top + ln.height * 0.5)).collect();
    for &y in &ys {
        for x in [-50.0, 0.0, 1.0, 7.5, 33.3, 120.0, l.width, l.width + 50.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let o = l.hit_test(x, y);
            assert!(o <= len, "hit_test gave {o} past the text length {len}");
            let (o, _) = l.hit(x, y);
            assert!(o <= len, "hit gave {o} past the text length {len}");
        }
    }
    for line in 0..l.lines.len() + 1 {
        for (a, b) in [(0, len), (0, usize::MAX), (len / 2, len), (len, 0), (1, 2)] {
            l.line_range(line, a, b, &mut |_, _| {});
        }
        let _ = l.line_runs(line);
    }
    for w in [0.0, -1.0, 10.0, 50.0, f32::NAN] {
        let _ = l.ellipsize(fc, w);
        for n in [0, 1, 2, 100] {
            let _ = l.clamped(fc, n, w);
        }
    }
    let _ = l.fragmented(&[TextPiece { line: 1, dx: 5.0, dy: 5.0 }, TextPiece { line: 99, dx: 0.0, dy: 0.0 }]);
    if !l.lines.is_empty() {
        let f = l.fragmented(&[TextPiece { line: 1, dx: 500.0, dy: -3.0 }]);
        for o in 0..=len {
            let _ = f.caret(o);
        }
        let _ = f.hit_test(510.0, 0.0);
        let _ = f.hit(f32::NAN, f32::NAN);
    }
}

#[test]
fn fuzz_layout_nasty_values() {
    let fc = coll();
    let fc = std::panic::AssertUnwindSafe(&fc);
    fuzz(0..2500, |seed| {
        let mut r = Rng::new(seed);
        let parts: Vec<(String, TextStyle)> = (0..1 + r.below(3)).map(|_| (text(&mut r, 6), style(&mut r, true))).collect();
        let spans: Vec<Span> = parts.iter().map(|(t, s)| Span { text: t, style: *s }).collect();
        let len: usize = parts.iter().map(|p| p.0.len()).sum();
        let o = options(&mut r);
        let inlines: Vec<InlineBox> = if r.below(4) == 0 {
            let mut v: Vec<InlineBox> = (0..r.below(3))
                .map(|_| InlineBox {
                    offset: r.below(len + 3),
                    width: *r.pick(&[0.0, 10.0, 500.0, -5.0, f32::NAN]),
                    height: *r.pick(&[0.0, 10.0, 500.0, -5.0, f32::NAN]),
                    align: *r.pick(&[InlineAlign::Top, InlineAlign::Bottom, InlineAlign::Middle, InlineAlign::Baseline(5.0), InlineAlign::Baseline(f32::NAN)]),
                    kind: *r.pick(&[InlineKind::Lead, InlineKind::Trail, InlineKind::Atomic]),
                })
                .collect();
            v.sort_by_key(|b| b.offset);
            v
        } else {
            Vec::new()
        };
        let l = layout_inline(&fc, &spans, &inlines, &o);
        assert_eq!(l.text_len, len);
        poke(&fc, &l, len);
    });
}

/// Sane sizes: the caret of every cluster boundary is finite and inside
/// its line, and (for text of one direction) a hit test at the caret gives
/// the offset back.
#[test]
fn fuzz_caret_round_trip() {
    caret_round_trip(false);
}

/// The same with joiners (U+200D) in the text: see
/// `a_joiner_at_a_line_end_splits_its_cluster`.
#[test]
#[ignore = "bug: a joiner at a line end leaves its character out of carets and selections"]
fn fuzz_caret_round_trip_with_joiners() {
    caret_round_trip(true);
}

/// Bug: a zero width joiner or non-joiner (bidi class BN) at the end of a
/// line gets the paragraph's level (UAX #9 rule L1), so it can be in
/// another run than the character it belongs to. Both have one cluster.
/// The run of the character then ends at its own cluster: `BidiRun.start
/// == end` for a run of one character. Carets, hit tests and selections
/// find a run by `start <= offset < end`, so they never find this one:
/// a selection of the whole line does not cover the character.
/// Here: Latin text, then Hebrew, then a non-joiner as Persian and
/// Hebrew keyboards type it, in a left-to-right paragraph.
#[test]
#[ignore = "bug: a joiner at a line end leaves its character out of carets and selections"]
fn a_joiner_at_a_line_end_splits_its_cluster() {
    let fc = coll();
    let s = TextStyle { font: FontId(0), size: 16.0, ..TextStyle::default() };
    let mut bad = Vec::new();
    for (t, direction) in [("ab\u{200D}", Direction::Rtl), ("\u{05D0}\u{05D1} ab\u{200D}", Direction::Rtl), ("ab \u{05D0}\u{05D1}\u{200C}", Direction::Ltr), ("ab \u{05D0}\u{05D1}\u{200D}", Direction::Ltr)] {
        let l = layout(&fc, &[Span { text: t, style: s }], &LayoutOptions { direction, ..Default::default() });
        let runs: Vec<(usize, usize, f32)> = l.line_runs(0).iter().map(|r| (r.start, r.end, r.width)).collect();
        let mut covered = 0.0;
        l.line_range(0, 0, usize::MAX, &mut |a, b| covered += b - a);
        if (covered - l.lines[0].width).abs() > 0.5 {
            bad.push(format!("{t:?} ({direction:?}): the selection of all covers {covered} of {} pixels; runs (start, end, width) {runs:?}", l.lines[0].width));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn caret_round_trip(joiners: bool) {
    let fc = coll();
    let fc = std::panic::AssertUnwindSafe(&fc);
    fuzz(0..2500, |seed| {
        let mut r = Rng::new(seed);
        let t = text(&mut r, 10);
        if !joiners && t.contains('\u{200D}') {
            return;
        }
        let s = TextStyle { font: FontId(0), size: 16.0, ..TextStyle::default() };
        let o = LayoutOptions { max_width: *r.pick(&[None, Some(60.0), Some(200.0)]), direction: *r.pick(&[Direction::Auto, Direction::Ltr, Direction::Rtl]), ..Default::default() };
        let l = layout(&fc, &[Span { text: &t, style: s }], &o);
        assert!(!l.lines.is_empty(), "{t:?}: no lines");
        assert!(l.width.is_finite() && l.height.is_finite(), "{t:?}: size {} x {}", l.width, l.height);
        // lines cover the text in order
        let mut at = 0;
        for ln in &l.lines {
            assert!(ln.start <= ln.end && ln.end <= t.len(), "{t:?}: line {}..{}", ln.start, ln.end);
            assert!(ln.start >= at, "{t:?}: line starts at {} before {at}", ln.start);
            assert!(ln.glyph_start <= ln.glyph_end && ln.glyph_end <= l.glyphs.len());
            at = ln.end;
        }
        for g in &l.glyphs {
            assert!(g.x.is_finite() && g.y.is_finite(), "{t:?}: glyph at {} {}", g.x, g.y);
            assert!(g.cluster <= t.len() && t.is_char_boundary(g.cluster), "{t:?}: cluster {}", g.cluster);
        }
        let mut i = 0;
        loop {
            let (x, top, h) = l.caret(i);
            assert!(x.is_finite() && top.is_finite() && h.is_finite(), "{t:?}: caret({i}) = {x} {top} {h}");
            let back = l.hit_test(x, top + h * 0.5);
            assert!(t.is_char_boundary(back), "{t:?}: hit_test gave {back}, inside a character");
            assert!(grapheme::is_boundary(&t, back) || t[..back].ends_with('\r'), "{t:?}: hit_test gave {back}, inside a cluster");
            if l.runs.is_empty() && o.max_width.is_none() {
                // the same place on screen: the caret of `back` is where the caret of `i` is
                let (bx, btop, _) = l.caret(back);
                assert!((bx - x).abs() < 0.01 && btop == top, "{t:?}: caret({i}) = ({x},{top}) but hit_test gives {back} at ({bx},{btop})");
            }
            if i >= t.len() {
                break;
            }
            i = grapheme::next_boundary(&t, i);
        }
        // a selection of the whole text covers something on every line with text
        for (n, ln) in l.lines.iter().enumerate() {
            let mut any = false;
            l.line_range(n, 0, usize::MAX, &mut |a, b| {
                assert!(a.is_finite() && b.is_finite() && a <= b + 0.01, "{t:?}: range {a}..{b}");
                any = true;
            });
            if ln.width > 0.0 {
                let glyphs: Vec<(usize, f32)> = l.glyphs[ln.glyph_start..ln.glyph_end].iter().map(|g| (g.cluster, g.x)).collect();
                let runs: Vec<(usize, usize, u8, f32, f32)> = l.line_runs(n).iter().map(|r| (r.start, r.end, r.level, r.x, r.width)).collect();
                assert!(any, "{t:?} ({:?}, {:?}): line {n} ({}..{}, x {}, rtl {}) has width {} but no selection piece; glyphs (cluster, x) {glyphs:?}; runs (start, end, level, x, width) {runs:?}", o.max_width, o.direction, ln.start, ln.end, ln.x, ln.rtl, ln.width);
            }
        }
    });
}

// ---- TextBuffer against a String -------------------------------------------

#[test]
fn fuzz_text_buffer() {
    fuzz(0..1500, |seed| {
        let mut r = Rng::new(seed);
        let mut model = text(&mut r, 8);
        let mut b = TextBuffer::new(&model);
        for _ in 0..40 {
            let cuts: Vec<usize> = (0..=model.len()).filter(|&i| model.is_char_boundary(i)).collect();
            let (mut x, mut y) = (*r.pick(&cuts), *r.pick(&cuts));
            if x > y {
                std::mem::swap(&mut x, &mut y);
            }
            match r.below(4) {
                0 => {
                    b.restyle(x, y, &|a| a.bold = !a.bold);
                }
                _ => {
                    let ins = text(&mut r, 3);
                    b.replace(x, y, &RichText::plain(ins.clone()));
                    model.replace_range(x..y, &ins);
                }
            }
            assert_eq!(b.text(), model);
            assert_eq!(b.len(), model.len());
            assert!(b.eq_str(&model));
            assert_eq!(b.paragraph_count(), model.split('\n').count());
            for i in 0..=model.len() + 2 {
                assert_eq!(b.is_char_boundary(i), i <= model.len() && model.is_char_boundary(i), "{model:?} is_char_boundary({i})");
                let _ = b.attrs_at(i);
                let _ = b.paragraph_of(i);
                let _ = b.window(i, 1);
            }
            let (p, q) = (*r.pick(&cuts).min(&model.len()), model.len());
            if model.is_char_boundary(p) {
                assert_eq!(b.slice(p, q), model[p..q]);
                assert_eq!(b.slice_rich(p, q).text, model[p..q]);
            }
        }
    });
}

// ---- the font parser with broken data ---------------------------------------

struct Sink(usize);
impl OutlineSink for Sink {
    fn move_to(&mut self, _: f32, _: f32) {
        self.0 += 1;
    }
    fn line_to(&mut self, _: f32, _: f32) {
        self.0 += 1;
    }
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
        self.0 += 1;
    }
    fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
        self.0 += 1;
    }
    fn close(&mut self) {}
}

struct Paint(usize);
impl ColorPainter for Paint {
    fn push_transform(&mut self, _: [f32; 6]) {
        self.0 += 1;
    }
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _: GlyphId) {
        self.0 += 1;
    }
    fn push_clip_box(&mut self, _: [f32; 4]) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: &Brush) {
        self.0 += 1;
    }
    fn push_layer(&mut self, _: CompositeMode) {}
    fn pop_layer(&mut self) {}
}

/// The table directory of an sfnt file: (tag, offset, length).
fn tables(data: &[u8]) -> Vec<([u8; 4], usize, usize)> {
    let n = u16::from_be_bytes([data[4], data[5]]) as usize;
    (0..n)
        .map(|i| {
            let e = &data[12 + 16 * i..28 + 16 * i];
            let u = |a: usize| u32::from_be_bytes([e[a], e[a + 1], e[a + 2], e[a + 3]]) as usize;
            ([e[0], e[1], e[2], e[3]], u(8), u(12))
        })
        .collect()
}

/// Use a font made of broken bytes the way the library does.
fn use_font(data: Vec<u8>, r: &mut Rng) -> bool {
    let Ok(f) = Font::from_bytes(data) else { return false };
    let _ = (f.metrics(), f.family_name(), f.traits(), f.is_cff(), f.has_kerning(), f.memory());
    let n = f.glyph_count();
    let mut glyphs: Vec<u16> = vec![0, 1, 2, 3, n.wrapping_sub(1), n, n.wrapping_add(1), 0xFFFF, 36, 37, 68, 100, 500];
    for c in ['a', 'f', 'i', 'A', ' ', '\u{0301}', '\u{0644}', '\u{0627}', '\u{05D0}', '\u{1F600}', '\u{2764}', '\u{10FFFF}', '\u{221A}', '('] {
        if let Some(g) = f.glyph_id(c) {
            glyphs.push(g.0);
        }
    }
    for _ in 0..6 {
        glyphs.push(r.next() as u16);
    }
    let fit = Fit { ppem: 16.0, hint: true, embolden: 0.5 };
    for &g in &glyphs {
        let g = GlyphId(g);
        let _ = f.advance(g);
        let mut s = Sink(0);
        let _ = f.outline(g, &mut s);
        let _ = f.outline_fitted(g, &fit, &mut s);
        let _ = f.outline_styled(g, &fit, 300, true, &mut s);
        let _ = f.component_count(g);
        let _ = f.kerning(g, GlyphId(glyphs[0]));
        let _ = f.kerning(GlyphId(36), g);
        let _ = f.glyph_kind(g);
        let mut p = Paint(0);
        let _ = f.paint_color_glyph(g, 0xFF00_0000, &mut p);
        let _ = f.color_clip_box(g);
        let _ = f.bitmap_glyph(g, 16.0);
        let _ = f.svg_glyph(g);
        if let Some(m) = f.math() {
            let _ = (m.italic_correction(g), m.top_accent(g), m.is_extended_shape(g), m.min_connector_overlap());
            let _ = m.variants(g, true).count();
            let _ = m.assembly(g, false);
            let _ = m.kern(g, MathCorner::TopRight, 100.0);
        }
    }
    let _ = f.zones();
    let axes: Vec<Axis> = f.axes().to_vec();
    if !axes.is_empty() {
        let v = f.with_variations(&[(*b"wght", 900.0), (*b"wdth", -1e9), (*b"slnt", f32::NAN)]);
        let mut s = Sink(0);
        for &g in glyphs.iter().take(8) {
            let _ = v.outline(GlyphId(g), &mut s);
            let _ = v.advance(GlyphId(g));
        }
        let _ = v.zones();
    }
    // lay out text with it: shaping, ligatures, marks, kerning
    let mut fc = FontCollection::new();
    let id = fc.add(f);
    let style = TextStyle { font: id, size: 16.0, ..TextStyle::default() };
    for t in ["office fi ffl AV To.", "e\u{0301}a\u{0308}\u{0301}", "\u{0627}\u{0644}\u{0633}\u{0644}\u{0627}\u{0645} \u{0644}\u{0627}", "\u{05D0}\u{05B8}\u{05D1}", "\u{1F600}\u{2764}\u{FE0F} 0123456789"] {
        let l = layout(&fc, &[Span { text: t, style: TextStyle { tabular: true, ..style } }], &LayoutOptions { max_width: Some(80.0), ..Default::default() });
        for o in 0..=t.len() {
            let _ = l.caret(o);
        }
        let _ = l.ellipsize(&fc, 20.0);
    }
    true
}

/// CFF outlines and the MATH table (the math font of rf-math).
#[test]
fn fuzz_broken_font_cff_math() {
    fuzz_font("../rf-math/fonts/latinmodern-math.otf", 0..2000);
}

/// A variable font of the system (fvar, gvar, avar, HVAR). Skipped when
/// the font is not installed.
#[test]
fn fuzz_broken_font_variable() {
    let path = "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf";
    if !std::path::Path::new(path).exists() {
        println!("note: {path} not found, skipping");
        return;
    }
    fuzz_font(path, 0..1000);
}

fn fuzz_font(path: &str, seeds: std::ops::Range<u64>) {
    let path = if path.starts_with('/') { path.to_string() } else { format!("{}/{path}", env!("CARGO_MANIFEST_DIR")) };
    let name = path.clone();
    let total = seeds.end - seeds.start;
    let parsed = std::sync::atomic::AtomicUsize::new(0);
    let good = std::fs::read(path).unwrap();
    let tabs = tables(&good);
    let good = std::panic::AssertUnwindSafe(&good);
    let tabs = std::panic::AssertUnwindSafe(&tabs);
    fuzz(seeds, |seed| {
        let tabs: &[([u8; 4], usize, usize)] = &tabs;
        let good: &[u8] = &good;
        let mut r = Rng::new(seed);
        let mut data = good.to_vec();
        match r.below(10) {
            0 => {
                // cut the file
                let n = r.below(data.len());
                data.truncate(n);
            }
            1 => {
                // break the table directory
                for _ in 0..1 + r.below(4) {
                    let i = 12 + r.below(16 * tabs.len());
                    data[i] = r.next() as u8;
                }
            }
            _ => {
                // break bytes inside one table, mostly near its start (headers, offsets, counts)
                let (_, off, len) = *r.pick(tabs);
                if len == 0 || off + len > data.len() {
                    return;
                }
                for _ in 0..1 + r.below(6) {
                    let span = if r.below(3) == 0 { len } else { len.min(64 + r.below(400)) };
                    let i = off + r.below(span);
                    let any = r.next() as u8;
                    data[i] = *r.pick(&[0u8, 0xFF, 0x7F, 0x80, 1, any]);
                }
            }
        }
        if use_font(data, &mut r) {
            parsed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    eprintln!("{name}: {} of {total} broken fonts were taken by the parser", parsed.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn fuzz_broken_font_sans() {
    fuzz_font("../../assets/fonts/NotoSans-Regular.ttf", 0..1500);
}

#[test]
fn fuzz_broken_font_arabic() {
    fuzz_font("tests/fonts/NotoSansArabicUI-subset.ttf", 0..10000);
}

#[test]
fn fuzz_broken_font_hebrew() {
    fuzz_font("tests/fonts/NotoSansHebrew-subset.ttf", 0..10000);
}

#[test]
fn fuzz_broken_font_color() {
    for f in ["NotoColrV1-subset.ttf", "TwemojiColrV0-subset.ttf", "NotoCbdt-subset.ttf", "NotoSbix-subset.ttf", "TwemojiSvg-subset.ttf"] {
        fuzz_font(&format!("tests/fonts/{f}"), 0..6000);
    }
}
