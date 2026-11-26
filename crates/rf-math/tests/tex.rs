//! TeX to the formula tree. The tree is shown as MathML: short to write
//! and exact (every attribute the parser sets is there).

use rf_math::tree::{Form, Node, Op, Style, Variant};
use rf_math::{mathml, tex};

/// The MathML of TeX, without the `<math>` element around it.
fn ml(src: &str) -> String {
    let node = tex::parse(src).unwrap_or_else(|e| panic!("{src}: {e}"));
    let all = mathml::write(&node, false);
    all.strip_prefix("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">").unwrap().strip_suffix("</math>").unwrap().to_string()
}

fn error(src: &str) -> String {
    tex::parse(src).expect_err(src).to_string()
}

#[test]
fn scripts_fractions_and_roots() {
    assert_eq!(ml("x^2"), "<msup><mi>x</mi><mn>2</mn></msup>");
    assert_eq!(ml("x_i^2"), "<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>");
    assert_eq!(ml("x^{a+b}"), "<msup><mi>x</mi><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow></msup>");
    assert_eq!(ml(r"\frac{a}{b}"), "<mfrac><mi>a</mi><mi>b</mi></mfrac>");
    // an argument without braces is one token
    assert_eq!(ml(r"\frac12"), "<mfrac><mn>1</mn><mn>2</mn></mfrac>");
    assert_eq!(ml(r"\sqrt{x+1}"), "<msqrt><mi>x</mi><mo>+</mo><mn>1</mn></msqrt>");
    assert_eq!(ml(r"\sqrt[3]{x}"), "<mroot><mi>x</mi><mn>3</mn></mroot>");
    assert_eq!(ml(r"\binom{n}{k}"), "<mo form=\"prefix\" stretchy=\"true\" symmetric=\"true\">(</mo><mfrac linethickness=\"0em\"><mi>n</mi><mi>k</mi></mfrac><mo form=\"postfix\" stretchy=\"true\" symmetric=\"true\">)</mo>");
    // primes join the base; a power goes on the primed base
    assert_eq!(ml("f'"), "<msup><mi>f</mi><mo>′</mo></msup>");
    assert_eq!(ml("f''^2"), "<msup><msup><mi>f</mi><mo>″</mo></msup><mn>2</mn></msup>");
    // the tree itself
    assert_eq!(tex::parse("x^2").unwrap(), Node::superscript(Node::ident("x"), Node::number("2")));
}

#[test]
fn numbers_letters_and_signs() {
    assert_eq!(ml("3.14 + 2."), "<mn>3.14</mn><mo>+</mo><mn>2</mn><mo stretchy=\"false\">.</mo>");
    assert_eq!(ml("ab"), "<mi>a</mi><mi>b</mi>");
    // a minus with something before it is binary; after an operator it is a sign
    assert_eq!(ml("a - b"), "<mi>a</mi><mo>−</mo><mi>b</mi>");
    assert_eq!(ml("a = -b"), "<mi>a</mi><mo>=</mo><mo form=\"prefix\">−</mo><mi>b</mi>");
    assert_eq!(ml("(-b)"), "<mo stretchy=\"false\">(</mo><mo form=\"prefix\">−</mo><mi>b</mi><mo stretchy=\"false\">)</mo>");
    assert_eq!(ml(r"a \not= b \neq c"), "<mi>a</mi><mo>≠</mo><mi>b</mi><mo>≠</mo><mi>c</mi>");
    assert_eq!(ml(r"\alpha\Gamma\infty"), "<mi>α</mi><mstyle mathvariant=\"normal\"><mi>Γ</mi></mstyle><mstyle mathvariant=\"normal\"><mi>∞</mi></mstyle>");
    assert_eq!(ml(r"x \, y \quad z"), "<mi>x</mi><mspace width=\"0.167em\"/><mi>y</mi><mspace width=\"1em\"/><mi>z</mi>");
    assert_eq!(ml(r"\{ x \mid x > 0 \}"), "<mo stretchy=\"false\">{</mo><mi>x</mi><mo>∣</mo><mi>x</mi><mo>&gt;</mo><mn>0</mn><mo stretchy=\"false\">}</mo>");
    assert_eq!(ml("a % a comment\n+ b"), "<mi>a</mi><mo>+</mo><mi>b</mi>");
}

#[test]
fn big_operators_and_limits() {
    // a sum takes limits (above and below in display style)
    assert_eq!(ml(r"\sum_{i=1}^n i"), "<munderover accent=\"false\"><mo>∑</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover><mi>i</mi>");
    // an integral keeps its scripts at the side, unless \limits says so
    assert_eq!(ml(r"\int_0^1 f"), "<msubsup><mo>∫</mo><mn>0</mn><mn>1</mn></msubsup><mi>f</mi>");
    assert_eq!(ml(r"\int\limits_0^1"), "<munderover accent=\"false\"><mo movablelimits=\"false\">∫</mo><mn>0</mn><mn>1</mn></munderover>");
    assert_eq!(ml(r"\sum\nolimits_i"), "<msub><mo movablelimits=\"false\">∑</mo><mi>i</mi></msub>");
    assert_eq!(ml(r"\lim_{x \to 0} f"), "<munder accentunder=\"false\"><mo form=\"prefix\" lspace=\"0em\" rspace=\"0.167em\" movablelimits=\"true\">lim</mo><mrow><mi>x</mi><mo>→</mo><mn>0</mn></mrow></munder><mi>f</mi>");
    assert_eq!(ml(r"\displaystyle\sum"), "<mstyle displaystyle=\"true\" scriptlevel=\"0\"><mo>∑</mo></mstyle>");
}

#[test]
fn function_names_get_thin_spaces() {
    // next to an ordinary atom: a thin space; next to a bracket: none
    assert_eq!(ml(r"2\sin x"), "<mn>2</mn><mo form=\"prefix\" lspace=\"0.167em\" rspace=\"0.167em\" movablelimits=\"false\">sin</mo><mi>x</mi>");
    assert_eq!(ml(r"\sin(x)"), "<mo form=\"prefix\" lspace=\"0em\" rspace=\"0em\" movablelimits=\"false\">sin</mo><mo stretchy=\"false\">(</mo><mi>x</mi><mo stretchy=\"false\">)</mo>");
    assert_eq!(ml(r"\sin^2\theta"), "<msup><mo form=\"prefix\" lspace=\"0em\" rspace=\"0.167em\" movablelimits=\"false\">sin</mo><mn>2</mn></msup><mi>θ</mi>");
    assert_eq!(ml(r"\operatorname{rank} A"), "<mo form=\"prefix\" lspace=\"0em\" rspace=\"0.167em\" movablelimits=\"false\">rank</mo><mi>A</mi>");
}

#[test]
fn delimiters() {
    let open = "<mo form=\"prefix\" stretchy=\"true\" symmetric=\"true\">(</mo>";
    let close = "<mo form=\"postfix\" stretchy=\"true\" symmetric=\"true\">)</mo>";
    assert_eq!(ml(r"\left( x \right)"), format!("{open}<mi>x</mi>{close}"));
    // a plain bracket keeps its size
    assert_eq!(ml("(x)"), "<mo stretchy=\"false\">(</mo><mi>x</mi><mo stretchy=\"false\">)</mo>");
    // `.` is no delimiter; \middle grows with the others
    assert_eq!(ml(r"\left. x \middle| y \right]"), "<mi>x</mi><mo form=\"infix\" lspace=\"0.167em\" rspace=\"0.167em\" stretchy=\"true\" symmetric=\"true\">|</mo><mi>y</mi><mo form=\"postfix\" stretchy=\"true\" symmetric=\"true\">]</mo>");
    assert_eq!(ml(r"\left\langle x \right\rangle"), "<mo form=\"prefix\" stretchy=\"true\" symmetric=\"true\">⟨</mo><mi>x</mi><mo form=\"postfix\" stretchy=\"true\" symmetric=\"true\">⟩</mo>");
    assert_eq!(ml(r"\big( x \big)"), "<mo minsize=\"1.2em\" maxsize=\"1.2em\" stretchy=\"true\" symmetric=\"true\">(</mo><mi>x</mi><mo minsize=\"1.2em\" maxsize=\"1.2em\" stretchy=\"true\" symmetric=\"true\">)</mo>");
    // inside a group the delimiters are a row of their own
    let Node::Row(list) = tex::parse(r"a \left( x \right) b").unwrap() else { panic!("a row") };
    assert_eq!(list.len(), 3);
    assert!(matches!(&list[1], Node::Row(inner) if inner.len() == 3 && matches!(&inner[0], Node::Op(Op { form: Some(Form::Prefix), stretchy: Some(true), .. }))));
}

#[test]
fn alphabets_text_and_colour() {
    assert_eq!(ml(r"\mathbf{v}"), "<mstyle mathvariant=\"bold\"><mi>v</mi></mstyle>");
    assert_eq!(ml(r"\mathbb{R}"), "<mstyle mathvariant=\"double-struck\"><mi>R</mi></mstyle>");
    assert_eq!(ml(r"\mathcal{L}"), "<mstyle mathvariant=\"script\"><mi>L</mi></mstyle>");
    assert_eq!(ml(r"\mathrm{d}x"), "<mstyle mathvariant=\"normal\"><mi>d</mi></mstyle><mi>x</mi>");
    assert_eq!(ml(r"\mathit{ab}"), "<mstyle mathvariant=\"italic\"><mi>a</mi><mi>b</mi></mstyle>");
    assert_eq!(tex::parse(r"\mathfrak{g}").unwrap(), Node::Style(Style { variant: Some(Variant::Fraktur), ..Style::default() }, Box::new(Node::ident("g"))));
    // text keeps its spaces
    assert_eq!(ml(r"\text{if } x"), "<mtext>if </mtext><mi>x</mi>");
    assert_eq!(ml(r"\color{red} x"), "<mstyle mathcolor=\"#ff0000\"><mi>x</mi></mstyle>");
    assert_eq!(ml(r"\textcolor{#0080ff}{x} y"), "<mstyle mathcolor=\"#0080ff\"><mi>x</mi></mstyle><mi>y</mi>");
}

#[test]
fn accents() {
    assert_eq!(ml(r"\hat{x}"), "<mover accent=\"true\"><mi>x</mi><mo stretchy=\"false\">\u{302}</mo></mover>");
    assert_eq!(ml(r"\widehat{ab}"), "<mover accent=\"true\"><mrow><mi>a</mi><mi>b</mi></mrow><mo stretchy=\"true\">\u{302}</mo></mover>");
    assert_eq!(ml(r"\vec{v}"), "<mover accent=\"true\"><mi>v</mi><mo stretchy=\"false\">\u{20D7}</mo></mover>");
    assert_eq!(ml(r"\overline{AB}"), "<mover accent=\"true\"><mrow><mi>A</mi><mi>B</mi></mrow><mo stretchy=\"true\">‾</mo></mover>");
    assert_eq!(ml(r"\underline{x}"), "<munder accentunder=\"true\"><mi>x</mi><mo>_</mo></munder>");
    // a script on a brace goes under it
    assert_eq!(ml(r"\underbrace{x}_{n}"), "<munder accentunder=\"false\"><munder accentunder=\"true\"><mi>x</mi><mo stretchy=\"true\">⏟</mo></munder><mi>n</mi></munder>");
    assert_eq!(ml(r"\overset{?}{=}"), "<mover accent=\"false\"><mo>=</mo><mo>?</mo></mover>");
}

#[test]
fn environments() {
    let open = "<mo form=\"prefix\" stretchy=\"true\" symmetric=\"true\">";
    let close = "<mo form=\"postfix\" stretchy=\"true\" symmetric=\"true\">";
    let cells = "<mtr><mtd><mi>a</mi></mtd><mtd><mi>b</mi></mtd></mtr><mtr><mtd><mi>c</mi></mtd><mtd><mi>d</mi></mtd></mtr></mtable>";
    assert_eq!(ml(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"), format!("{open}(</mo><mtable columnspacing=\"1em\">{cells}{close})</mo>"));
    assert_eq!(ml(r"\begin{bmatrix} a & b \\ c & d \\ \end{bmatrix}"), format!("{open}[</mo><mtable columnspacing=\"1em\">{cells}{close}]</mo>"));
    assert_eq!(ml(r"\begin{matrix} a & b \\ c & d \end{matrix}"), format!("<mtable columnspacing=\"1em\">{cells}"));
    // aligned: right then left columns, and the relation after & is spaced as one
    assert_eq!(
        ml(r"\begin{aligned} a &= b \\ c &= d + e \end{aligned}"),
        "<mtable columnalign=\"right left\" columnspacing=\"0em\" rowspacing=\"0.3em\" displaystyle=\"true\"><mtr><mtd><mi>a</mi></mtd><mtd><mo form=\"infix\">=</mo><mi>b</mi></mtd></mtr><mtr><mtd><mi>c</mi></mtd><mtd><mo form=\"infix\">=</mo><mi>d</mi><mo>+</mo><mi>e</mi></mtd></mtr></mtable>"
    );
    assert_eq!(ml(r"\begin{cases} 1 & x \\ 2 & y \end{cases}"), format!("{open}{{</mo><mtable columnalign=\"left\" columnspacing=\"1em\"><mtr><mtd><mn>1</mn></mtd><mtd><mi>x</mi></mtd></mtr><mtr><mtd><mn>2</mn></mtd><mtd><mi>y</mi></mtd></mtr></mtable>"));
    assert_eq!(ml(r"\begin{array}{lr} a & b \end{array}"), "<mtable columnalign=\"left right\" columnspacing=\"1em\"><mtr><mtd><mi>a</mi></mtd><mtd><mi>b</mi></mtd></mtr></mtable>");
}

#[test]
fn errors_say_what_and_where() {
    assert_eq!(error(r"\frac{a}"), "something is missing at the end (at 8)");
    assert_eq!(error("x^"), "something is missing at the end (at 2)");
    assert_eq!(error(r"a + \foo"), r"unknown command \foo (at 4)");
    assert_eq!(error("{x"), "missing '}' (at 0)");
    assert_eq!(error("x}"), "'}' without '{' (at 2)");
    assert_eq!(error(r"\left( x"), r"\left without \right (at 8)");
    assert_eq!(error("a & b"), r"'&' and '\\' need an environment like \begin{aligned} (at 3)");
    assert_eq!(error("x^2^3"), "two superscripts on one base (use braces) (at 4)");
    assert_eq!(error(r"\begin{foo} x \end{foo}"), "unknown environment 'foo' (at 6)");
    assert_eq!(error(r"\begin{matrix} x \end{pmatrix}"), r"\begin{matrix} ends with another \end (at 30)");
    assert_eq!(error(r"\color{nope} x"), "unknown colour 'nope' (at 12)");
    // odd input never panics
    for src in ["", " ", "\\", "^", "_", "{}", "{{{{", "\\left", "\\sqrt[", "\\begin{", "\\text{", "'", "&&", "\\\\", "\u{1F600}", "a\u{0}b"] {
        let _ = tex::parse(src);
    }
}
