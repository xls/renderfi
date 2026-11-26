//! Layout metrics: where glyphs and rules go, checked against the numbers
//! of the font's `MATH` table (Latin Modern Math, 1000 units per em).

use renderfi::rf_text::{Font, FontCollection, FontId, GlyphId, MathConstant as C, OutlineSink};
use rf_math::{Item, Layout, Metrics, Node, layout, mathml, tex};

const SIZE: f32 = 20.0;
/// Pixels per font unit at `SIZE`.
const K: f32 = SIZE / 1000.0;

struct Fixture {
    fonts: FontCollection,
    font: FontId,
    face: Font,
}

fn fixture() -> Fixture {
    let mut fonts = FontCollection::new();
    let face = rf_math::bundled_font();
    let font = fonts.add(face.clone());
    Fixture { fonts, font, face }
}

/// The lowest and highest point of an outline.
struct Ink([f32; 4]);

impl OutlineSink for Ink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.line_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0 = [self.0[0].min(x), self.0[1].min(y), self.0[2].max(x), self.0[3].max(y)];
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.line_to(cx, cy);
        self.line_to(x, y);
    }
    fn cubic_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.line_to(ax, ay);
        self.line_to(bx, by);
        self.line_to(x, y);
    }
    fn close(&mut self) {}
}

/// A glyph of a layout with its ink box in pixels (y down, 0 = baseline).
#[derive(Clone, Copy, Debug)]
struct G {
    glyph: GlyphId,
    x: f32,
    y: f32,
    size: f32,
    color: Option<u32>,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

impl Fixture {
    fn lay_node(&self, node: &Node, size: f32, display: bool) -> Layout {
        layout(node, &self.fonts, self.font, size, display, &mut Metrics::default())
    }

    /// TeX in inline style at `SIZE`.
    fn inline(&self, src: &str) -> Layout {
        self.lay_node(&tex::parse(src).unwrap(), SIZE, false)
    }

    /// TeX in display style at `SIZE`.
    fn display(&self, src: &str) -> Layout {
        self.lay_node(&tex::parse(src).unwrap(), SIZE, true)
    }

    fn mathml(&self, src: &str) -> Layout {
        self.lay_node(&mathml::parse(src).unwrap(), SIZE, false)
    }

    fn g(&self, c: char) -> GlyphId {
        self.face.glyph_id(c).unwrap_or_else(|| panic!("no glyph for {c}"))
    }

    fn advance(&self, c: char) -> f32 {
        self.face.advance(self.g(c)) * K
    }

    fn c(&self, c: C) -> f32 {
        self.face.math().unwrap().constant(c) * K
    }

    fn glyphs(&self, l: &Layout) -> Vec<G> {
        l.items
            .iter()
            .filter_map(|i| match *i {
                Item::Glyph { glyph, x, y, size, color, .. } => {
                    let mut ink = Ink([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
                    self.face.outline(glyph, &mut ink);
                    let k = size / 1000.0;
                    Some(G { glyph, x, y, size, color, left: x + ink.0[0] * k, right: x + ink.0[2] * k, top: y - ink.0[3] * k, bottom: y - ink.0[1] * k })
                }
                _ => None,
            })
            .collect()
    }

    /// The glyph of `c` in a layout.
    fn find(&self, l: &Layout, c: char) -> G {
        let id = self.g(c);
        self.glyphs(l).into_iter().find(|g| g.glyph == id).unwrap_or_else(|| panic!("{c} is not in the layout"))
    }
}

fn rules(l: &Layout) -> Vec<(f32, f32, f32, f32)> {
    l.items
        .iter()
        .filter_map(|i| match *i {
            Item::Rule { x, y, width, height, .. } => Some((x, y, width, height)),
            _ => None,
        })
        .collect()
}

#[track_caller]
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} is not {b}");
}

#[test]
fn a_letter() {
    let f = fixture();
    let l = f.inline("x");
    // one glyph: the italic x of the math alphabet, at the origin
    let [g] = f.glyphs(&l)[..] else { panic!("one glyph") };
    assert_eq!(g.glyph, f.g('𝑥'));
    assert_eq!((g.x, g.y, g.size), (0.0, 0.0, SIZE));
    near(l.width, f.advance('𝑥'));
    near(l.ascent, -g.top);
    near(l.axis, f.c(C::AxisHeight));
    near(l.axis, 5.0);
}

#[test]
fn alphabets_are_other_characters() {
    let f = fixture();
    let first = |l: Layout| f.glyphs(&l)[0].glyph;
    assert_eq!(first(f.inline(r"\mathrm{x}")), f.g('x'));
    assert_eq!(first(f.inline(r"\mathbf{x}")), f.g('𝐱'));
    assert_eq!(first(f.inline(r"\mathbb{R}")), f.g('ℝ'));
    assert_eq!(first(f.inline(r"\mathcal{L}")), f.g('ℒ'));
    assert_eq!(first(f.inline(r"\mathfrak{g}")), f.g('𝔤'));
    assert_eq!(first(f.inline(r"\alpha")), f.g('𝛼'));
    assert_eq!(first(f.inline(r"\Gamma")), f.g('Γ'), "capital Greek is upright in TeX");
    assert_eq!(first(f.inline("h")), f.g('ℎ'));
    assert_eq!(first(f.inline("7")), f.g('7'));
    // MathML: one letter is italic, a word is upright, mathvariant wins
    assert_eq!(first(f.mathml("<mi>x</mi>")), f.g('𝑥'));
    assert_eq!(first(f.mathml("<mi mathvariant=\"normal\">x</mi>")), f.g('x'));
    let word: Vec<GlyphId> = f.glyphs(&f.mathml("<mi>sin</mi>")).iter().map(|g| g.glyph).collect();
    assert_eq!(word, [f.g('s'), f.g('i'), f.g('n')]);
    assert_eq!(first(f.mathml("<mi>Γ</mi>")), f.g('𝛤'), "MathML: every single letter is italic");
}

#[test]
fn scripts_use_the_font_shifts_and_scale() {
    let f = fixture();
    let math = f.face.math().unwrap();
    // superscript: 70 percent, raised by SuperscriptShiftUp, after the lean of the x
    let l = f.inline("x^2");
    let (x, two) = (f.find(&l, '𝑥'), f.find(&l, '2'));
    near(two.size, 14.0);
    near(two.y, -f.c(C::SuperscriptShiftUp));
    near(two.y, -7.26);
    near(two.x, f.advance('𝑥') + math.italic_correction(x.glyph) * K);
    near(l.width, two.x + f.advance('2') * 0.7 + f.c(C::SpaceAfterScript));
    // subscript: lowered by SubscriptShiftDown, right after the advance
    let l = f.inline("x_2");
    let two = f.find(&l, '2');
    near(two.y, f.c(C::SubscriptShiftDown));
    near(two.x, f.advance('𝑥'));
    // both: at least SubSuperscriptGapMin between them
    let l = f.inline("x_1^2");
    let (one, two) = (f.find(&l, '1'), f.find(&l, '2'));
    assert!(one.top - two.bottom >= f.c(C::SubSuperscriptGapMin) - 0.01, "{one:?} {two:?}");
    // a script of a script is 50 percent
    let l = f.inline("x^{y^z}");
    near(f.find(&l, '𝑦').size, 14.0);
    near(f.find(&l, '𝑧').size, 10.0);
    // a tall base lifts the superscript (SuperscriptBaselineDropMax below its top)
    let l = f.display(r"\left( \frac{a}{b} \right)^2");
    let two = f.find(&l, '2');
    assert!(-two.y > f.c(C::SuperscriptShiftUp) + 3.0, "{two:?}");
    // under a root superscripts are raised less (cramped)
    let l = f.inline(r"\sqrt{x^2}");
    near(f.find(&l, '2').y, -f.c(C::SuperscriptShiftUpCramped));
    // a prime joins the base at full size
    let l = f.inline("f'");
    let prime = f.find(&l, '′');
    assert_eq!((prime.size, prime.y), (SIZE, 0.0));
}

#[test]
fn fractions() {
    let f = fixture();
    let t = f.c(C::FractionRuleThickness);
    near(t, 0.8);
    // display style: numerator and denominator at text size
    let l = f.display(r"\frac{a}{b}");
    let (a, b) = (f.find(&l, '𝑎'), f.find(&l, '𝑏'));
    assert_eq!((a.size, b.size), (SIZE, SIZE));
    near(a.y, -f.c(C::FractionNumeratorDisplayStyleShiftUp));
    near(b.y, f.c(C::FractionDenominatorDisplayStyleShiftDown));
    // the bar is centred on the axis and as wide as the wider part
    let [(x, y, w, h)] = rules(&l)[..] else { panic!("one rule") };
    near(h, t);
    near(y + h / 2.0, -l.axis);
    near(w, f.advance('𝑎').max(f.advance('𝑏')));
    near(l.width, w + 2.0 * x);
    // both parts are centred over the bar
    near(a.x + f.advance('𝑎') / 2.0, x + w / 2.0);
    near(b.x + f.advance('𝑏') / 2.0, x + w / 2.0);
    // the gaps to the bar are at least what the font asks
    assert!(y - a.bottom >= f.c(C::FractionNumDisplayStyleGapMin) - 0.01);
    assert!(b.top - (y + h) >= f.c(C::FractionDenomDisplayStyleGapMin) - 0.01);
    // inline style: script size and smaller shifts
    let l = f.inline(r"\frac{a}{b}");
    let (a, b) = (f.find(&l, '𝑎'), f.find(&l, '𝑏'));
    near(a.size, 14.0);
    near(a.y, -f.c(C::FractionNumeratorShiftUp));
    near(b.y, f.c(C::FractionDenominatorShiftDown));
    // \dfrac in a line is a display fraction; a fraction in a fraction is smaller
    assert_eq!(f.find(&f.inline(r"\dfrac{a}{b}"), '𝑎').size, SIZE);
    near(f.find(&f.inline(r"\frac{\frac{a}{b}}{c}"), '𝑎').size, 10.0);
    // no bar: a stack with the gap of the font
    let l = f.display(r"\binom{n}{k}");
    assert!(rules(&l).is_empty());
    let (n, k) = (f.find(&l, '𝑛'), f.find(&l, '𝑘'));
    assert!(k.top - n.bottom >= f.c(C::StackDisplayStyleGapMin) - 0.01);
    // MathML: linethickness
    let l = f.mathml("<mfrac linethickness=\"3px\"><mi>a</mi><mi>b</mi></mfrac>");
    near(rules(&l)[0].3, 3.0);
}

#[test]
fn radicals() {
    let f = fixture();
    let l = f.inline(r"\sqrt{x}");
    let x = f.find(&l, '𝑥');
    let [(rx, ry, rw, rh)] = rules(&l)[..] else { panic!("one rule") };
    near(rh, f.c(C::RadicalRuleThickness));
    // the rule is over the body, at least the font's gap above it
    near(rw, f.advance('𝑥'));
    near(rx, x.x);
    assert!(x.top - (ry + rh) >= f.c(C::RadicalVerticalGap) - 0.01);
    near(l.ascent, -ry + f.c(C::RadicalExtraAscender));
    // the sign ends where the rule starts, and its top is the rule's top
    let sign = f.glyphs(&l)[1];
    near(sign.top, ry);
    near(sign.x + f.face.advance(sign.glyph) * K, rx);
    assert!(sign.bottom >= x.bottom - 0.01, "the sign reaches below the body");
    // a tall body takes a bigger sign of the font
    let tall = f.display(r"\sqrt{\frac{a}{b}}");
    let big = f.glyphs(&tall).into_iter().find(|g| f.face.math().unwrap().variants(f.g('√'), true).any(|v| v.0 == g.glyph)).expect("a variant of the radical");
    assert!(big.bottom - big.top > sign.bottom - sign.top + 5.0);
    // the index sits in the crook of the sign (over its short stroke), at script-script size
    let l = f.inline(r"\sqrt[3]{x}");
    let three = f.find(&l, '3');
    near(three.size, 10.0);
    let sign = f.glyphs(&l).into_iter().find(|g| g.size == SIZE && g.glyph != f.g('𝑥')).unwrap();
    assert!(three.left >= sign.left && three.right < sign.right && three.bottom < (sign.top + sign.bottom) / 2.0, "{three:?} {sign:?}");
}

#[test]
fn big_operators_and_limits() {
    let f = fixture();
    let math = f.face.math().unwrap();
    let sum = f.g('∑');
    // inline: the base glyph, limits at the side
    let l = f.inline(r"\sum_{i=1}^{n} x");
    let (s, n, i) = (f.find(&l, '∑'), f.find(&l, '𝑛'), f.find(&l, '𝑖'));
    assert!(n.x >= s.x + f.advance('∑') - 0.01 && i.x >= s.x + f.advance('∑') - 0.01);
    assert!(n.y < 0.0 && i.y > 0.0);
    // display: a bigger glyph of the font, at least DisplayOperatorMinHeight, centred on the axis
    let l = f.display(r"\sum_{i=1}^{n} x");
    let glyphs = f.glyphs(&l);
    let s = glyphs.iter().find(|g| math.variants(sum, true).any(|v| v.0 == g.glyph)).expect("a display variant");
    assert!(s.bottom - s.top >= f.c(C::DisplayOperatorMinHeight) - 0.5, "{s:?}");
    near((s.top + s.bottom) / 2.0, -l.axis);
    // the limits are above and below, centred on the operator
    let (n, i) = (f.find(&l, '𝑛'), f.find(&l, '𝑖'));
    let middle = s.x + f.face.advance(s.glyph) * K / 2.0;
    assert!(n.bottom <= s.top - f.c(C::UpperLimitGapMin) + 0.01, "{n:?} {s:?}");
    assert!(i.top >= s.bottom + f.c(C::LowerLimitGapMin) - 0.01, "{i:?} {s:?}");
    near(n.x + f.advance('𝑛') * 0.7 / 2.0, middle);
    // an integral keeps its scripts at the side in display style too;
    // the lower one moves back under the lean of the sign
    let l = f.display(r"\int_0^1 x");
    let int = f.glyphs(&l)[0];
    let (zero, one) = (f.find(&l, '0'), f.find(&l, '1'));
    let advance = f.face.advance(int.glyph) * K;
    near(one.x, int.x + advance);
    near(zero.x, int.x + advance - math.italic_correction(int.glyph) * K);
    assert!(math.italic_correction(int.glyph) > 100.0);
    // \limits puts them above and below
    let l = f.display(r"\int\limits_0^1 x");
    assert!(f.find(&l, '1').bottom < f.glyphs(&l)[0].top);
    // a limit name: below in display style, at the side in a line
    assert!(f.find(&f.display(r"\lim_{n} x"), '𝑛').x < f.advance('l') * 3.0);
    assert!(f.find(&f.inline(r"\lim_{n} x"), '𝑛').x > f.advance('l') * 3.0);
}

#[test]
fn stretchy_delimiters_cover_their_content() {
    let f = fixture();
    let math = f.face.math().unwrap();
    let paren = f.g('(');
    // a plain bracket keeps its size
    let l = f.display(r"(\frac{a}{b})");
    assert_eq!(f.glyphs(&l)[0].glyph, paren);
    // \left takes the smallest variant that covers the content, centred on the axis
    let l = f.display(r"\left( \frac{a}{b} \right)");
    let glyphs = f.glyphs(&l);
    let (a, b) = (f.find(&l, '𝑎'), f.find(&l, '𝑏'));
    let open = glyphs.iter().find(|g| math.variants(paren, true).any(|v| v.0 == g.glyph)).expect("a variant of the bracket");
    assert_ne!(open.glyph, paren);
    let content = b.bottom - a.top;
    assert!(open.bottom - open.top >= content * 0.9, "{open:?} covers {content}");
    near((open.top + open.bottom) / 2.0, -l.axis);
    // taller than every variant: built from parts, the extender repeated
    let l = f.display(r"\left( \begin{matrix} 1 \\ 2 \\ 3 \\ 4 \\ 5 \\ 6 \\ 7 \\ 8 \end{matrix} \right)");
    let parts = math.assembly(paren, true);
    let extender = parts.iter().find(|p| p.extender).unwrap().glyph;
    let glyphs = f.glyphs(&l);
    let first = glyphs.iter().position(|g| g.glyph == parts[0].glyph).expect("the bottom hook");
    let pieces: Vec<G> = glyphs[first..].iter().copied().take_while(|g| parts.iter().any(|p| p.glyph == g.glyph)).collect();
    assert!(pieces.iter().filter(|g| g.glyph == extender).count() >= 2, "{pieces:?}");
    // the pieces go up without a hole, each overlapping the one before
    for w in pieces.windows(2) {
        assert!(w[1].bottom >= w[0].top + math.min_connector_overlap() * K - 0.01, "{w:?}");
        assert!(w[1].top < w[0].top);
    }
    let (top, bottom) = (pieces.last().unwrap().top, pieces[0].bottom);
    let (one, eight) = (f.find(&l, '1'), f.find(&l, '8'));
    assert!(bottom - top >= (eight.bottom - one.top) * 0.9);
    near((top + bottom) / 2.0, -l.axis);
    // the bracket is as wide as its parts: the content does not run into it
    assert!(one.left >= pieces.iter().map(|g| g.right).fold(0.0, f32::max) - 2.0);
    // \big has a fixed size
    let l = f.inline(r"\big( x");
    let g = f.glyphs(&l).into_iter().find(|g| g.glyph != f.g('𝑥')).unwrap();
    assert!(g.bottom - g.top >= 1.2 * SIZE - 0.5 && g.bottom - g.top < 1.8 * SIZE, "{g:?}");
    // MathML: fences stretch without being asked
    let l = f.mathml("<mrow><mo>(</mo><mfrac><mfrac><mi>a</mi><mi>b</mi></mfrac><mi>c</mi></mfrac><mo>)</mo></mrow>");
    assert_ne!(f.glyphs(&l)[2].glyph, paren);
    assert!(!f.glyphs(&l).iter().any(|g| g.glyph == paren));
}

#[test]
fn operators_are_spaced_by_their_form() {
    let f = fixture();
    let width = |src: &str| f.inline(src).width;
    let adv = |s: &str| s.chars().map(|c| f.advance(c)).sum::<f32>();
    let em = |n: f32| n / 18.0 * SIZE;
    // a relation: 5/18 em on both sides; a binary operator: 4/18; a comma: 3/18 after
    near(width("a=b"), adv("𝑎=𝑏") + 2.0 * em(5.0));
    near(width("a+b"), adv("𝑎+𝑏") + 2.0 * em(4.0));
    near(width("a,b"), adv("𝑎,𝑏") + em(3.0));
    // a sign has no space; two operators share the wider space
    near(width("-b"), adv("−𝑏"));
    near(width("a=-b"), adv("𝑎=−𝑏") + 2.0 * em(5.0));
    // brackets have none
    near(width("(a)"), adv("(𝑎)"));
    // a function name: a thin space to its argument, none to a bracket
    near(width(r"\sin x"), adv("sin𝑥") + em(3.0));
    near(width(r"\sin(x)"), adv("sin(𝑥)"));
    // in a script nothing is spaced
    let l = f.inline("x^{a+b}");
    let (a, plus, b) = (f.find(&l, '𝑎'), f.find(&l, '+'), f.find(&l, '𝑏'));
    near(plus.x - a.x, f.advance('𝑎') * 0.7);
    near(b.x - plus.x, f.advance('+') * 0.7);
    // MathML attributes win over the dictionary
    near(f.mathml("<mi>a</mi><mo lspace=\"1em\" rspace=\"0\">=</mo><mi>b</mi>").width, adv("𝑎=𝑏") + SIZE);
}

#[test]
fn accents_sit_on_their_base() {
    let f = fixture();
    let l = f.inline(r"\hat{x}");
    let (x, hat) = (f.find(&l, '𝑥'), f.find(&l, '\u{302}'));
    // over the base, near the place the font gives for accents on this letter
    assert!(hat.bottom <= x.top + 1.0 && hat.bottom > x.top - 4.0, "{hat:?} {x:?}");
    let attach = f.face.math().unwrap().top_accent(x.glyph).unwrap() * K;
    assert!(((hat.left + hat.right) / 2.0 - attach).abs() < 1.5, "{hat:?} attach {attach}");
    near(l.width, f.advance('𝑥'));
    // a tall base moves the accent up
    let tall = f.inline(r"\hat{A}");
    assert!(f.find(&tall, '\u{302}').top < hat.top - 3.0);
    // a wide hat is a wider glyph, not wider than the base
    let l = f.inline(r"\widehat{abc}");
    let wide = f.glyphs(&l).into_iter().find(|g| ![f.g('𝑎'), f.g('𝑏'), f.g('𝑐')].contains(&g.glyph)).unwrap();
    assert!(wide.right - wide.left > (hat.right - hat.left) * 1.5 && wide.right - wide.left <= l.width + 0.01, "{wide:?}");
    // a line over the base is a rule
    let l = f.inline(r"\overline{AB}");
    let [(x, y, w, h)] = rules(&l)[..] else { panic!("one rule") };
    near(h, f.c(C::OverbarRuleThickness));
    near(w, l.width - x);
    assert!(y + h <= f.find(&l, '𝐴').top - f.c(C::OverbarVerticalGap) + 0.01);
    // an arrow over the base is as long as the base
    let l = f.inline(r"\overrightarrow{ABC}");
    let arrow: Vec<G> = f.glyphs(&l).into_iter().filter(|g| g.top < f.find(&l, '𝐴').top - 1.0).collect();
    let (left, right) = (arrow.iter().map(|g| g.left).fold(f32::MAX, f32::min), arrow.iter().map(|g| g.right).fold(0.0, f32::max));
    assert!(right - left >= l.width - 2.0, "{left} {right} {}", l.width);
    // an arrow under text grows with the text
    let l = f.inline(r"x \xrightarrow{\text{a long text}} y");
    let (t, y) = (f.find(&l, 't'), f.find(&l, '𝑦'));
    assert!(y.x - f.find(&l, '𝑥').x > 60.0 && t.y < 0.0);
}

#[test]
fn tables() {
    let f = fixture();
    let l = f.display(r"\begin{matrix} a & b \\ c & d \end{matrix}");
    let [a, b, c, d] = ['𝑎', '𝑏', '𝑐', '𝑑'].map(|ch| f.find(&l, ch));
    // rows are a line of text apart (1.2 em), the table is centred on the axis
    near(c.y - a.y, 1.2 * SIZE);
    near(a.y, b.y);
    near((a.y - 0.84 * SIZE + c.y + 0.36 * SIZE) / 2.0, -l.axis);
    near(l.ascent - l.axis, l.descent + l.axis);
    // columns: centred cells, 1 em apart
    let col = |x: G, y: G, cx: char, cy: char| near(x.x + f.advance(cx) / 2.0, y.x + f.advance(cy) / 2.0);
    col(a, c, '𝑎', '𝑐');
    col(b, d, '𝑏', '𝑑');
    let first = f.advance('𝑎').max(f.advance('𝑐'));
    near(b.x + f.advance('𝑏') / 2.0 - (a.x + f.advance('𝑎') / 2.0), first / 2.0 + SIZE + f.advance('𝑏').max(f.advance('𝑑')) / 2.0);
    // aligned: the relation signs are under each other
    let l = f.display(r"\begin{aligned} a &= b \\ c + d &= e \end{aligned}");
    let eq: Vec<G> = f.glyphs(&l).into_iter().filter(|g| g.glyph == f.g('=')).collect();
    near(eq[0].x, eq[1].x);
    near(f.find(&l, '𝑎').x + f.advance('𝑎'), f.find(&l, '𝑑').x + f.advance('𝑑'));
    // cases: left-aligned columns, a brace that covers both rows
    let l = f.display(r"\begin{cases} 1 & x \\ 22 & y \end{cases}");
    near(f.find(&l, '1').x, f.glyphs(&l).iter().find(|g| g.glyph == f.g('2')).unwrap().x);
    let brace = f.glyphs(&l).into_iter().max_by(|a, b| (a.bottom - a.top).total_cmp(&(b.bottom - b.top))).unwrap();
    assert!(brace.bottom - brace.top > 2.0 * SIZE);
}

#[test]
fn spaces_phantoms_boxes_and_colour() {
    let f = fixture();
    near(f.inline(r"\quad").width, SIZE);
    near(f.inline(r"a\,b").width, f.advance('𝑎') + f.advance('𝑏') + 3.0 / 18.0 * SIZE);
    // a phantom takes room and draws nothing
    let l = f.inline(r"\phantom{xx}");
    assert!(l.items.is_empty());
    near(l.width, 2.0 * f.advance('𝑥'));
    assert!(l.ascent > 5.0);
    let l = f.mathml("<mpadded width=\"3em\" lspace=\"1em\" voffset=\"2px\"><mi>x</mi></mpadded>");
    near(l.width, 3.0 * SIZE);
    let x = f.find(&l, '𝑥');
    assert_eq!((x.x, x.y), (SIZE, -2.0));
    // a box is four rules around the body
    let l = f.inline(r"\boxed{x}");
    assert_eq!(rules(&l).len(), 4);
    assert!(rules(&l).iter().all(|r| r.0 >= -0.01 && r.0 + r.2 <= l.width + 0.01 && -r.1 <= l.ascent + 0.01 && r.1 + r.3 <= l.descent + 0.01));
    // a strike is a line from corner to corner
    let l = f.inline(r"\cancel{x}");
    assert!(matches!(l.items[..], [Item::Glyph { .. }, Item::Line { x0, x1, y0, y1, .. }] if x0 == 0.0 && x1 == l.width && y0 > y1));
    // colour: only where the source gives one
    assert_eq!(f.find(&f.inline("x"), '𝑥').color, None);
    let l = f.inline(r"a \textcolor{red}{x} b");
    assert_eq!(f.find(&l, '𝑥').color, Some(0xFFFF_0000));
    assert_eq!(f.find(&l, '𝑏').color, None);
    // an error is red, in a box
    let l = f.mathml("<mfoo/>");
    assert!(l.items.iter().all(|i| matches!(i, Item::Glyph { color: Some(0xFFD0_3030), .. } | Item::Rule { color: Some(0xFFD0_3030), .. })));
    assert_eq!(rules(&l).len(), 4);
    // mathsize
    near(f.find(&f.mathml("<mstyle mathsize=\"2em\"><mi>x</mi></mstyle>"), '𝑥').size, 2.0 * SIZE);
}

#[test]
fn a_layout_scales_with_the_font_size() {
    let f = fixture();
    let tree = tex::parse(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a} + \sum_{i=1}^{n} \left( \hat{x}_i \right)").unwrap();
    let (one, two) = (f.lay_node(&tree, 16.0, true), f.lay_node(&tree, 32.0, true));
    near(two.width, 2.0 * one.width);
    near(two.ascent, 2.0 * one.ascent);
    near(two.descent, 2.0 * one.descent);
    assert_eq!(one.items.len(), two.items.len());
    for (a, b) in one.items.iter().zip(&two.items) {
        match (*a, *b) {
            (Item::Glyph { glyph: g1, x: x1, y: y1, size: s1, .. }, Item::Glyph { glyph: g2, x: x2, y: y2, size: s2, .. }) => {
                assert_eq!(g1, g2);
                near(2.0 * x1, x2);
                near(2.0 * y1, y2);
                near(2.0 * s1, s2);
            }
            (Item::Rule { x: x1, width: w1, .. }, Item::Rule { x: x2, width: w2, .. }) => {
                near(2.0 * x1, x2);
                near(2.0 * w1, w2);
            }
            other => panic!("{other:?}"),
        }
    }
    // the same tree and size again: the same layout (the metrics are kept)
    let mut metrics = Metrics::default();
    let first = layout(&tree, &f.fonts, f.font, 16.0, true, &mut metrics);
    assert_eq!(layout(&tree, &f.fonts, f.font, 16.0, true, &mut metrics), first);
    assert_eq!(first, one);
}

#[test]
fn a_font_without_a_math_table_still_lays_out() {
    // Noto Sans: no MATH table, no math alphabets, no bigger brackets
    let noto = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let mut fonts = FontCollection::new();
    let font = fonts.add(Font::from_bytes(noto).unwrap());
    let tree = tex::parse(r"x^2 + \frac{a}{b} + \left( \sqrt{y} \right) + \sum_{i=1}^n i + \hat{x}").unwrap();
    let l = layout(&tree, &fonts, font, SIZE, true, &mut Metrics::default());
    assert!(l.width > 100.0 && l.ascent > 10.0 && l.descent > 5.0);
    near(l.axis, 5.0);
    assert!(rules(&l).len() >= 2, "a fraction bar and a radical rule");
    let x = fonts.get(font).unwrap().glyph_id('x').unwrap();
    assert!(matches!(l.items[0], Item::Glyph { glyph, .. } if glyph == x), "the plain x stands in for the italic one");
    assert!(matches!(l.items[1], Item::Glyph { size, y, .. } if size == 14.0 && y < -5.0));
    // an unknown font id: nothing, no panic
    assert_eq!(layout(&tree, &fonts, FontId(99), SIZE, true, &mut Metrics::default()), Layout::default());
}
