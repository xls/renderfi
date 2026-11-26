//! Math in Markdown: `$...$` in a line and `$$...$$` in display style.

use renderfi::{NodeId, Ui};
use rf_markdown::{Block, Inline, Markdown, inline, parse, to_html};

fn math(tex: &str, display: bool) -> Inline {
    Inline::Math { tex: tex.into(), display }
}

fn text(t: &str) -> Inline {
    Inline::Text(t.into())
}

#[test]
fn dollars_mark_math_in_a_line() {
    assert_eq!(inline::parse("Let $x^2$ be."), [text("Let "), math("x^2", false), text(" be.")]);
    assert_eq!(inline::parse("$$\\int_0^1 x\\,dx$$"), [math("\\int_0^1 x\\,dx", true)]);
    // what is inside is TeX, not Markdown: no emphasis, no code
    assert_eq!(inline::parse("$a_1 * b_2 * c$ and $`x`$"), [math("a_1 * b_2 * c", false), text(" and "), math("`x`", false)]);
    // prices stay text: a formula does not start or end at a space, and no digit follows it
    assert_eq!(inline::parse("It costs $5 and $6."), [text("It costs $5 and $6.")]);
    assert_eq!(inline::parse("from $ 5 to $10"), [text("from $ 5 to $10")]);
    assert_eq!(inline::parse("a $b$5"), [text("a $b$5")]);
    // an escaped dollar is a dollar, outside and inside
    assert_eq!(inline::parse("\\$x$ and $a \\$ b$"), [text("$x$ and "), math("a \\$ b", false)]);
    // no end: text
    assert_eq!(inline::parse("a $b and $$c"), [text("a $b and $$c")]);
    // a code span that starts first wins
    assert_eq!(inline::parse("`$x$`"), [Inline::Code("$x$".into())]);
    assert_eq!(inline::plain(&inline::parse("the $x^2$ term")), "the x^2 term");
}

#[test]
fn a_formula_on_its_own_lines_is_a_block() {
    let blocks = |src: &str| parse(src).into_iter().map(|b| b.block).collect::<Vec<_>>();
    assert_eq!(blocks("$$\nx = 1\n$$"), [Block::Math("x = 1".into())]);
    assert_eq!(blocks("$$ x = 1 $$"), [Block::Math("x = 1".into())]);
    // the lines inside are TeX: `- b` is no list, `# c` no heading
    assert_eq!(blocks("Text\n\n$$\na\n- b\n# c\n$$\n\nMore"), [Block::Paragraph("Text".into()), Block::Math("a\n- b\n# c".into()), Block::Paragraph("More".into())]);
    // no end before a blank line: a paragraph
    assert_eq!(blocks("$$ x\n\ny"), [Block::Paragraph("$$ x".into()), Block::Paragraph("y".into())]);
    // HTML as pandoc writes it for MathJax and KaTeX
    assert_eq!(to_html(&parse("A $x<1$ b\n\n$$\ny\n$$\n")), "<p>A <span class=\"math inline\">\\(x&lt;1\\)</span> b</p>\n<p><span class=\"math display\">\\[y\\]</span></p>\n");
}

fn type_name(ui: &Ui, n: NodeId) -> String {
    let ctx = ui.context();
    let ty = ctx.node(n).unwrap().ty;
    ctx.atom_name(ctx.registry().get(ty).unwrap().name).unwrap().to_string()
}

/// Every node of type `ty` under `n`.
fn all(ui: &Ui, n: NodeId, ty: &str, out: &mut Vec<NodeId>) {
    if type_name(ui, n) == ty {
        out.push(n);
    }
    for &c in &ui.context().node(n).unwrap().children {
        all(ui, c, ty, out);
    }
}

#[cfg(feature = "math")]
#[test]
fn formulas_are_math_nodes_and_the_font_loads_with_the_first_one() {
    let mut ui = Ui::with_threads(1);
    let mut md = Markdown::register(&mut ui).unwrap();
    ui.set_stylesheet("markdown", rf_markdown::STYLE).unwrap();
    let root = ui.load_markup(r#"<markdown id="doc" text="Only *text* here."/>"#).unwrap();
    ui.set_root(root).unwrap();
    let frame = |ui: &mut Ui, md: &mut Markdown| {
        for _ in 0..3 {
            ui.update(800.0, 600.0);
            md.frame(ui);
        }
    };
    frame(&mut ui, &mut md);
    // a document without math: no math type, no math font
    let fonts = ui.fonts().len();
    assert!(ui.context().remote().find_type("math").is_none());
    let doc = ui.find("doc").unwrap();
    md.set_text(&mut ui, doc, "Euler: $e^{i\\pi} + 1 = 0$ in a line.\n\n$$\n\\sum_{k=1}^{n} k = \\frac{n(n+1)}{2}\n$$\n\nAnd a price: $5.").unwrap();
    frame(&mut ui, &mut md);
    assert_eq!(ui.fonts().len(), fonts + 1, "the math font came with the first formula");
    let mut found = Vec::new();
    all(&ui, doc, "math", &mut found);
    let [inline, block] = found[..] else { panic!("two formulas, found {}", found.len()) };
    assert_eq!(ui.get(inline, "tex").unwrap().as_str(), Some("e^{i\\pi} + 1 = 0"));
    assert_eq!(ui.get(block, "class").unwrap().as_str(), Some("md-math block"));
    // the inline one flows in its paragraph; the block is a block of the document in display style
    assert_eq!(type_name(&ui, ui.context().node(inline).unwrap().parent.unwrap()), "md-p");
    let (i, b) = (ui.layout(inline).unwrap().rect, ui.layout(block).unwrap().rect);
    assert!(i.height < 24.0 && b.height > 30.0 && b.width > 600.0, "{i:?} {b:?}");
    assert_eq!(ui.accessible_name(inline), "e to the power i pi end power plus 1 equals 0");
    assert!(ui.take_warnings().is_empty());
    // an edit of the text around keeps the block formula's node
    md.set_text(&mut ui, doc, "Euler: $e^{i\\pi} + 1 = 0$ in one line.\n\n$$\n\\sum_{k=1}^{n} k = \\frac{n(n+1)}{2}\n$$\n\nAnd a price: $5.").unwrap();
    frame(&mut ui, &mut md);
    let mut again = Vec::new();
    all(&ui, doc, "math", &mut again);
    assert_eq!(again[1], block);
    assert_eq!(rf_math::stats(&mut ui, block).unwrap().layouts, 1);
}
