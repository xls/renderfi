//! MathML to the tree and back, and the spoken text.

use rf_math::tree::{Align, Form, Len, Node, Op, Style, Table, Variant, notation};
use rf_math::{mathml, speak, tex};

fn parse(src: &str) -> Node {
    mathml::parse(src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

/// What is inside `<math>` when the tree is written.
fn inner(node: &Node) -> String {
    let all = mathml::write(node, false);
    all.strip_prefix("<math xmlns=\"http://www.w3.org/1998/Math/MathML\">").unwrap().strip_suffix("</math>").unwrap().to_string()
}

#[test]
fn elements() {
    assert_eq!(parse("<mi>x</mi>"), Node::ident("x"));
    assert_eq!(parse("<mn>3.5</mn>"), Node::number("3.5"));
    assert_eq!(parse("<mtext> some  text </mtext>"), Node::text("some text"));
    assert_eq!(parse("<mfrac><mi>a</mi><mi>b</mi></mfrac>"), Node::frac(Node::ident("a"), Node::ident("b")));
    assert_eq!(parse("<msup><mi>x</mi><mn>2</mn></msup>"), Node::superscript(Node::ident("x"), Node::number("2")));
    assert_eq!(parse("<msub><mi>x</mi><mi>i</mi></msub>"), Node::subscript(Node::ident("x"), Node::ident("i")));
    assert_eq!(parse("<msqrt><mi>x</mi><mo>+</mo><mn>1</mn></msqrt>"), Node::Sqrt(Box::new(Node::Row(vec![Node::ident("x"), Node::op("+"), Node::number("1")]))));
    assert_eq!(parse("<mroot><mi>x</mi><mn>3</mn></mroot>"), Node::Root { base: Box::new(Node::ident("x")), index: Box::new(Node::number("3")) });
    assert_eq!(parse("<mspace width=\"2em\" height=\"1ex\"/>"), Node::Space { width: Len::em(2.0), height: Len::em(0.45), depth: Len::default() });
    assert_eq!(parse("<mphantom><mi>x</mi></mphantom>"), Node::Phantom(Box::new(Node::ident("x"))));
    assert_eq!(parse("<menclose notation=\"box updiagonalstrike\"><mi>x</mi></menclose>"), Node::Enclose(notation::BOX | notation::UP_STRIKE, Box::new(Node::ident("x"))));
    assert_eq!(parse("<merror><mtext>bad</mtext></merror>"), Node::Error(Box::new(Node::text("bad"))));
    assert_eq!(
        parse("<munderover><mo>∑</mo><mi>a</mi><mi>b</mi></munderover>"),
        Node::UnderOver { base: Box::new(Node::op("∑")), under: Some(Box::new(Node::ident("a"))), over: Some(Box::new(Node::ident("b"))), accent: None }
    );
    assert_eq!(parse("<mover accent=\"true\"><mi>x</mi><mo>^</mo></mover>"), Node::UnderOver { base: Box::new(Node::ident("x")), under: None, over: Some(Box::new(Node::op("^"))), accent: Some(true) });
    assert_eq!(
        parse("<mpadded width=\"3em\" lspace=\"1em\"><mi>x</mi></mpadded>"),
        Node::Padded { body: Box::new(Node::ident("x")), width: Some(Len::em(3.0)), height: None, depth: None, lspace: Len::em(1.0), voffset: Len::default() }
    );
    // several elements, or a <math> around them, are a row
    assert_eq!(parse("<mi>a</mi> <mo>+</mo> <mi>b</mi>"), Node::Row(vec![Node::ident("a"), Node::op("+"), Node::ident("b")]));
    assert_eq!(parse("<math><mi>a</mi><mo>+</mo><mi>b</mi></math>"), Node::Row(vec![Node::ident("a"), Node::op("+"), Node::ident("b")]));
    assert_eq!(parse("<!-- a comment --><mi>a</mi>"), Node::ident("a"));
    assert_eq!(parse(""), Node::Row(Vec::new()));
}

#[test]
fn attributes() {
    assert_eq!(
        parse("<mo form=\"prefix\" stretchy=\"false\" lspace=\"0.5em\" rspace='0' largeop=\"true\" movablelimits=\"false\" minsize=\"2em\">(</mo>"),
        Node::Op(Op { form: Some(Form::Prefix), stretchy: Some(false), lspace: Some(Len::em(0.5)), rspace: Some(Len::default()), largeop: Some(true), movablelimits: Some(false), minsize: Some(Len::em(2.0)), ..Op::new("(") })
    );
    assert_eq!(parse("<mfrac linethickness=\"0\"><mi>n</mi><mi>k</mi></mfrac>"), Node::Frac { num: Box::new(Node::ident("n")), den: Box::new(Node::ident("k")), thickness: Some(Len::default()) });
    // style attributes work on any element
    assert_eq!(parse("<mi mathvariant=\"bold\">v</mi>"), Node::Style(Style { variant: Some(Variant::Bold), ..Style::default() }, Box::new(Node::ident("v"))));
    assert_eq!(
        parse("<mstyle displaystyle=\"true\" scriptlevel=\"+1\" mathcolor=\"#f00\"><mi>x</mi></mstyle>"),
        Node::Style(Style { display: Some(true), level: Some((true, 1)), color: Some(0xFFFF_0000), ..Style::default() }, Box::new(Node::Row(vec![Node::ident("x")])))
    );
    assert_eq!(parse("<math display=\"block\"><mi>x</mi></math>"), Node::Style(Style { display: Some(true), ..Style::default() }, Box::new(Node::ident("x"))));
    assert_eq!(
        parse("<mtable columnalign=\"left right\" columnspacing=\"1em\"><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr></mtable>"),
        Node::Table(Table { rows: vec![vec![Node::Row(vec![Node::number("1")]), Node::Row(vec![Node::number("2")])]], align: vec![Align::Left, Align::Right], col_gap: vec![Len::em(1.0)], ..Table::default() })
    );
    let Node::Multiscripts { post, pre, .. } = parse("<mmultiscripts><mi>X</mi><mn>1</mn><mn>2</mn><mprescripts/><mn>3</mn><none/></mmultiscripts>") else { panic!("multiscripts") };
    assert_eq!(post, [(Some(Node::number("1")), Some(Node::number("2")))]);
    assert_eq!(pre, [(Some(Node::number("3")), None)]);
}

#[test]
fn entities() {
    assert_eq!(parse("<mi>&alpha;</mi>"), Node::ident("α"));
    assert_eq!(parse("<mo>&#x2211;</mo>"), Node::op("∑"));
    assert_eq!(parse("<mo>&#8747;</mo>"), Node::op("∫"));
    assert_eq!(parse("<mo>&InvisibleTimes;</mo>"), Node::op("\u{2062}"));
    assert_eq!(parse("<mo>&lt;</mo>"), Node::op("<"));
    assert_eq!(parse("<mtext>a &amp; b</mtext>"), Node::text("a & b"));
}

#[test]
fn mistakes_become_errors_in_place() {
    // a wrong element or child count is an merror node: the rest still shows
    let Node::Row(list) = parse("<mi>a</mi><mfrac><mi>b</mi></mfrac><mfoo/>") else { panic!("a row") };
    assert_eq!(list[0], Node::ident("a"));
    assert_eq!(list[1], Node::error("<mfrac> needs 2 children, found 1"));
    assert_eq!(list[2], Node::error("unknown element <mfoo>"));
    // broken markup is an error with a place
    let err = |src: &str| mathml::parse(src).expect_err(src).to_string();
    assert_eq!(err("<mi>x"), "<mi> is not closed (at 5)");
    assert_eq!(err("<mi>x</mn>"), "</mn> does not close <mi> (at 10)");
    assert_eq!(err("<mi>&nope;</mi>"), "unknown entity &nope; (at 4)");
    assert_eq!(err("<mo form=prefix>+</mo>"), "an attribute value needs quotes (at 9)");
    for src in ["<", "<<", "</", "<mi", "<mi a", "<mi a=", "<mi a='", "&", "<!--", "<mi>&#xFFFFFFFF;</mi>"] {
        let _ = mathml::parse(src);
    }
}

#[test]
fn written_mathml_reads_back_the_same() {
    for src in [
        r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"\sum_{k=1}^{n} k^2 \int_0^1 x\,dx \lim_{x\to0} \sin x",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix} \begin{aligned} a &= b \\ c &= d \end{aligned}",
        r"\hat{a} \overline{AB} \underbrace{x}_{n} \mathbb{R} \text{a < b & c} \color{red} x",
        r"\left( \frac{a}{b} \right)^2 \sqrt[3]{x} \big( \boxed{x} \cancel{y} \phantom{z}",
        r"{}^{14}_{6}\mathrm{C} \binom{n}{k} \displaystyle\sum \tfrac12 \hspace{2em} f'",
    ] {
        let tree = tex::parse(src).unwrap();
        let written = mathml::write(&tree, false);
        // reading wraps rows the writer left out: compare what is written again
        assert_eq!(mathml::write(&parse(&written), false), written, "{src}");
    }
    let tree = parse("<mmultiscripts><mi>X</mi><mn>1</mn><none/><mprescripts/><none/><mn>4</mn></mmultiscripts><mpadded width=\"2em\" voffset=\"1px\"><mi>x</mi></mpadded>");
    assert_eq!(inner(&parse(&inner(&tree))), inner(&tree));
    assert!(mathml::write(&Node::ident("x"), true).starts_with("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\">"));
}

#[test]
fn spoken_text() {
    let say = |src: &str| speak(&tex::parse(src).unwrap());
    assert_eq!(say(r"\frac{a}{b}"), "fraction a over b end fraction");
    assert_eq!(say(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"), "x equals fraction minus b plus or minus square root of b squared minus 4 a c end root over 2 a end fraction");
    assert_eq!(say(r"\sum_{i=1}^n i^2"), "sum from i equals 1 to n of i squared");
    assert_eq!(say(r"\int_0^1 x\,dx"), "integral from 0 to 1 of x d x");
    assert_eq!(say(r"\lim_{x \to 0} \frac{\sin x}{x}"), "limit as x to 0 of fraction sine x over x end fraction");
    assert_eq!(say(r"\sqrt[3]{x}"), "cube root of x end root");
    assert_eq!(say(r"\sqrt[n]{x}"), "root with index n of x end root");
    assert_eq!(say("x_i^3"), "x sub i cubed");
    assert_eq!(say("e^{i\\pi}"), "e to the power i pi end power");
    assert_eq!(say("x^n"), "x to the power n");
    assert_eq!(say("f'(x)"), "f prime open paren x close paren");
    assert_eq!(say(r"\hat{x} \vec{v} \overline{AB}"), "x hat v vector A B bar");
    assert_eq!(say(r"\mathbf{v} \in \mathbb{R}"), "bold v in double-struck R");
    assert_eq!(say(r"\alpha \leq \beta"), "alpha is less than or equal to beta");
    assert_eq!(say(r"\binom{n}{k}"), "open paren n choose k close paren");
    assert_eq!(say(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"), "open paren matrix with 2 rows and 2 columns, row 1: a, b; row 2: c, d end matrix close paren");
    assert_eq!(say(r"\begin{aligned} a &= b \\ c &= d \end{aligned}"), "a equals b; c equals d");
    assert_eq!(say(r"\boxed{x}"), "boxed x end box");
    // MathML: invisible operators are silent
    assert_eq!(speak(&parse("<mn>2</mn><mo>&InvisibleTimes;</mo><mi>x</mi>")), "2 x");
    assert_eq!(speak(&parse("<mfoo/>")), "error: unknown element <mfoo>");
}
