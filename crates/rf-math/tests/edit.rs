//! The model of the equation editor (`rf_math::edit`) without a `Ui`: the
//! caret through each part, selections of whole parts, typing with
//! templates, Backspace, the commands with undo and redo, the clipboard
//! forms and MathML that goes out and comes back the same.

use rf_math::edit::{Command, Editor, Geometry, Move, Pos, Step, Structure, normalize, slot};
use rf_math::{Metrics, Node, layout_edit, mathml, tex};

fn ed(src: &str) -> Editor {
    Editor::new(tex::parse(src).unwrap())
}

fn typed(text: &str) -> Editor {
    let mut e = Editor::default();
    e.type_text(text);
    e
}

fn step(item: usize, slot: usize) -> Step {
    Step { item, slot }
}

fn pos(path: &[(usize, usize)], at: usize) -> Pos {
    Pos::new(path.iter().map(|&(i, s)| step(i, s)).collect(), at)
}

/// Where the rows of the editor's formula are, from a real layout.
fn geo(e: &Editor) -> Geometry {
    let mut fonts = renderfi::FontCollection::new();
    let font = fonts.add(rf_math::bundled_font());
    let (tree, overlay) = e.display_tree();
    let l = layout_edit(&tree, &fonts, font, 20.0, true, &mut Metrics::default());
    Geometry::build(&tree, &l, overlay.as_ref())
}

/// Every caret place from the start to the end with Right, then back with Left.
fn walk(e: &mut Editor) -> Vec<Pos> {
    e.set_selection(Pos::default(), Pos::default());
    let mut out = vec![e.caret().clone()];
    while e.move_caret(Move::Right, false, None) {
        out.push(e.caret().clone());
        assert!(out.len() < 200, "Right does not end");
    }
    let mut back = vec![e.caret().clone()];
    while e.move_caret(Move::Left, false, None) {
        back.push(e.caret().clone());
    }
    back.reverse();
    assert_eq!(out, back, "Left visits the places of Right in the other order");
    out
}

// ---- the caret through each part -----------------------------------------------------

#[test]
fn the_caret_goes_through_a_fraction() {
    let mut e = ed(r"\frac{a}{b}+c");
    let places = walk(&mut e);
    assert_eq!(places, [pos(&[], 0), pos(&[(0, 0)], 0), pos(&[(0, 0)], 1), pos(&[(0, 1)], 0), pos(&[(0, 1)], 1), pos(&[], 1), pos(&[], 2), pos(&[], 3)]);
    // Up and Down go between numerator and denominator
    let g = geo(&e);
    e.set_selection(pos(&[(0, 0)], 1), pos(&[(0, 0)], 1));
    assert!(e.move_caret(Move::Down, false, Some(&g)));
    assert_eq!(*e.caret(), pos(&[(0, 1)], 1));
    assert!(e.move_caret(Move::Up, false, Some(&g)));
    assert_eq!(*e.caret(), pos(&[(0, 0)], 1));
    assert!(!e.move_caret(Move::Up, false, Some(&g)), "nothing above the numerator");
}

#[test]
fn the_caret_goes_through_roots_and_scripts() {
    // a square root: one row
    let mut e = ed(r"\sqrt{x}");
    assert_eq!(walk(&mut e), [pos(&[], 0), pos(&[(0, 0)], 0), pos(&[(0, 0)], 1), pos(&[], 1)]);
    // a root: the index first, then the radicand
    let mut e = ed(r"\sqrt[3]{x}");
    assert_eq!(walk(&mut e), [pos(&[], 0), pos(&[(0, 1)], 0), pos(&[(0, 1)], 1), pos(&[(0, 0)], 0), pos(&[(0, 0)], 1), pos(&[], 1)]);
    // scripts: the base, the superscript, the subscript
    let mut e = ed(r"x_i^2");
    assert_eq!(walk(&mut e), [pos(&[], 0), pos(&[(0, 0)], 0), pos(&[(0, 0)], 1), pos(&[(0, 2)], 0), pos(&[(0, 2)], 1), pos(&[(0, 1)], 0), pos(&[(0, 1)], 1), pos(&[], 1)]);
    let g = geo(&e);
    e.set_selection(pos(&[(0, 0)], 1), pos(&[(0, 0)], 1));
    assert!(e.move_caret(Move::Up, false, Some(&g)));
    assert_eq!(e.caret().path, [step(0, 2)], "Up from the base: the superscript");
    assert!(e.move_caret(Move::Down, false, Some(&g)));
    assert_eq!(e.caret().path, [step(0, 1)], "Down from the superscript: the subscript");
    // limits: below, above; the sign is no place to type
    let mut e = ed(r"\sum_{i}^{n}");
    assert_eq!(walk(&mut e), [pos(&[], 0), pos(&[(0, 1)], 0), pos(&[(0, 1)], 1), pos(&[(0, 2)], 0), pos(&[(0, 2)], 1), pos(&[], 1)]);
    // an accent: only the base
    let mut e = ed(r"\hat{x}");
    assert_eq!(walk(&mut e), [pos(&[], 0), pos(&[(0, 0)], 0), pos(&[(0, 0)], 1), pos(&[], 1)]);
}

#[test]
fn the_caret_goes_through_matrices_and_fences() {
    let mut e = ed(r"\begin{pmatrix}a & b \\ c & d\end{pmatrix}");
    let places = walk(&mut e);
    // the fences, the matrix, four cells
    let cells: Vec<_> = places.iter().filter(|p| p.path.len() == 2 && p.at == 1).map(|p| p.path[1].slot).collect();
    assert_eq!(cells, [0, 1, 2, 3]);
    let g = geo(&e);
    e.set_selection(pos(&[(0, 1), (0, 1)], 1), pos(&[(0, 1), (0, 1)], 1));
    assert!(e.move_caret(Move::Down, false, Some(&g)));
    assert_eq!(e.caret().path[1], step(0, 3), "Down: the cell below");
    assert_eq!(e.state().structure, Structure::Matrix);
    assert_eq!((e.state().rows, e.state().cols, e.state().row, e.state().col), (2, 2, 1, 1));
    // Home and End go to the ends of the row
    e.move_caret(Move::Home, false, None);
    assert_eq!(e.caret().at, 0);
    // fences: one row between them
    let mut e = typed("(a");
    assert_eq!(e.tex(), r"\left(a\right)");
    assert_eq!(walk(&mut e), [pos(&[], 0), pos(&[(0, 1)], 0), pos(&[(0, 1)], 1), pos(&[], 1)]);
}

#[test]
fn a_click_lands_at_the_nearest_place() {
    let e = ed(r"\frac{12}{345}+x");
    let g = geo(&e);
    // every caret place is found again from its own point
    for path in g.paths() {
        let row = g.row_geo(path).unwrap();
        for (i, x) in row.xs.iter().enumerate() {
            let p = Pos::new(path.clone(), i);
            let (_, top, bottom) = g.caret(&p).unwrap();
            let found = g.nearest(*x, (top + bottom) / 2.0).unwrap();
            assert_eq!(g.caret(&found).map(|c| c.0), Some(*x), "{p:?} -> {found:?}");
        }
    }
    // a point over the denominator lands in it
    let den = g.row_geo(&[step(0, 1)]).unwrap();
    let p = g.nearest(den.xs[1] + 0.5, (den.top + den.bottom) / 2.0).unwrap();
    assert_eq!(p.path, [step(0, 1)]);
    // far to the right: the end of the formula
    assert_eq!(g.nearest(1000.0, 0.0).unwrap(), pos(&[], 3));
}

// ---- selections ------------------------------------------------------------------

#[test]
fn shift_selects_whole_parts() {
    let mut e = ed(r"a+\frac{b}{c}");
    // in the numerator: Shift+Right over b, then out: the whole fraction
    e.set_selection(pos(&[(2, 0)], 0), pos(&[(2, 0)], 0));
    e.move_caret(Move::Right, true, None);
    assert_eq!(e.selection(), Some((vec![step(2, 0)], 0, 1)));
    e.move_caret(Move::Right, true, None);
    assert_eq!(e.selection(), Some((vec![], 2, 3)), "past the end of the numerator: the fraction");
    e.move_caret(Move::Left, true, None);
    e.move_caret(Move::Left, true, None);
    assert_eq!(e.selection(), Some((vec![], 1, 3)));
    assert_eq!(tex::write(&e.selected().unwrap()), r"+\frac{b}{c}");
    // an anchor and a caret in two rows: the run of the row both are in
    e.set_selection(pos(&[(2, 1)], 1), pos(&[], 0));
    assert_eq!(e.selection(), Some((vec![], 0, 3)));
    // Left collapses to the start
    e.move_caret(Move::Left, false, None);
    assert_eq!((e.selection(), e.caret().clone()), (None, pos(&[], 0)));
}

#[test]
fn a_selection_is_always_whole_items_of_one_row() {
    let sources = [r"\frac{a+b}{\sqrt{c}}", r"x_i^{2}+\begin{pmatrix}1 & 2 \\ 3 & 4\end{pmatrix}", r"\sum_{k=1}^{n}k^2=\left(\frac{n}{2}\right)", r"\sqrt[3]{\frac{1}{x}}"];
    let moves = [Move::Left, Move::Right, Move::Up, Move::Down, Move::Home, Move::End];
    let mut seed = 0x5eed_u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for src in sources {
        let mut e = ed(src);
        let g = geo(&e);
        let places: Vec<Pos> = g.paths().flat_map(|p| (0..g.row_geo(p).unwrap().xs.len()).map(|i| Pos::new(p.clone(), i))).collect();
        for _ in 0..300 {
            match next() % 3 {
                0 => {
                    let (a, b) = (&places[next() % places.len()], &places[next() % places.len()]);
                    e.set_selection(a.clone(), b.clone());
                }
                _ => {
                    e.move_caret(moves[next() % moves.len()], next() % 2 == 0, Some(&g));
                }
            }
            if let Some((path, s, end)) = e.selection() {
                assert!(s < end && end <= e.row(&path).len(), "{src}: {s}..{end} of {path:?}");
                // the selection is a list of whole items that writes as a formula
                let sel = e.selected().unwrap();
                assert!(mathml::parse(&mathml::write(&sel, false)).is_ok());
                assert!(tex::parse(&tex::write(&sel)).is_ok(), "{src}: {}", tex::write(&sel));
            }
            assert!(e.row(&e.caret().path).len() >= e.caret().at, "the caret is in its row");
        }
    }
}

// ---- typing ------------------------------------------------------------------------

#[test]
fn typing_makes_items_and_templates() {
    assert_eq!(typed("2x+1=y").tex(), "2x+1=y");
    let e = typed("2x+1");
    let Node::Row(items) = e.tree() else { panic!() };
    assert!(matches!(&items[..], [Node::Number(a), Node::Ident(x), Node::Op(p), Node::Number(b)] if a == "2" && x == "x" && p.text == "+" && b == "1"));
    // a number is one mn when it goes out
    assert!(typed("12").mathml(false).contains("<mn>12</mn>"));
    // / makes a fraction of the operand before it
    let mut e = typed("a+2b/3");
    assert_eq!(e.tex(), r"a+\frac{2b}{3}");
    e.type_text("-");
    assert_eq!(e.tex(), r"a+\frac{2b}{3-}", "typing stays in the denominator");
    // nothing before: the caret goes to the numerator
    let e = typed("/1");
    assert_eq!(e.tex(), r"\frac{1}{}");
    // ^ and _
    let mut e = typed("x^2");
    assert_eq!(e.state().structure, Structure::Script);
    e.move_caret(Move::Right, false, None);
    e.type_text("+x_i");
    assert_eq!(e.tex(), "x^2+x_i");
    // a second ^ goes into the superscript that is there
    let mut e = typed("x_1");
    e.move_caret(Move::Right, false, None);
    e.type_text("^2");
    assert_eq!(e.tex(), "x_1^2");
    // names: functions, roots, letters
    assert_eq!(typed("sinx").tex(), r"\sin x");
    assert_eq!(typed("sqrtx").tex(), r"\sqrt{x}");
    assert_eq!(typed("2pi").tex(), r"2\pi");
    assert_eq!(typed("sum").state().structure, Structure::Limits);
    // a \ command
    let mut e = typed(r"\alpha");
    assert_eq!(e.command_text(), Some("alpha"));
    e.type_text(" +1");
    assert_eq!(e.tex(), r"\alpha+1");
    assert_eq!(typed(r"\frac1").tex(), r"\frac{1}{}");
    // joins of signs
    assert_eq!(typed("a<=b").tex(), r"a\leq b");
    assert_eq!(typed("x->0").tex(), r"x\to0");
    // fences grow with what is in them, and ) steps out
    let mut e = typed("(1/2");
    e.move_caret(Move::Right, false, None);
    e.type_text(")^2");
    assert_eq!(e.tex(), r"\left(\frac{1}{2}\right)^2");
    // typed text replaces the selection
    let mut e = typed("a+b");
    e.run(&Command::SelectAll);
    e.type_text("c");
    assert_eq!(e.tex(), "c");
}

// ---- Backspace -----------------------------------------------------------------------

#[test]
fn backspace_takes_structure_apart_sensibly() {
    // after a fraction: into its denominator
    let mut e = typed("1/2");
    e.move_caret(Move::Right, false, None);
    assert_eq!(e.caret().path.len(), 0);
    e.run(&Command::DeleteBackward);
    assert_eq!((e.caret().path.clone(), e.caret().at), (vec![step(0, 1)], 1), "into the denominator from the right");
    assert_eq!(e.tex(), r"\frac{1}{2}");
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), r"\frac{1}{}");
    // an empty denominator: the fraction is its numerator again
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), "1");
    assert_eq!(*e.caret(), pos(&[], 1));
    // an empty script goes
    let mut e = typed("x^2");
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), "x^{}");
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), "x");
    assert_eq!(*e.caret(), pos(&[], 1));
    // an empty template goes at once
    let mut e = typed("a/");
    e.run(&Command::DeleteBackward);
    let mut e2 = typed("sqrt");
    e2.move_caret(Move::Right, false, None);
    e2.run(&Command::DeleteBackward);
    assert_eq!((e.tex(), e2.tex()), ("a".to_string(), String::new()));
    // at the start of a radicand: the root is taken apart
    let mut e = typed("sqrtab");
    e.move_caret(Move::Home, false, None);
    e.run(&Command::DeleteBackward);
    assert_eq!((e.tex(), e.caret().clone()), ("ab".to_string(), pos(&[], 0)));
    // at the start of fences: they go
    let mut e = typed("(ab");
    e.move_caret(Move::Home, false, None);
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), "ab");
    // a root with an empty index becomes a square root
    let mut e = ed(r"\sqrt[]{x}");
    e.set_selection(pos(&[(0, 0)], 0), pos(&[(0, 0)], 0));
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), r"\sqrt{x}");
    // a selection goes as a whole
    let mut e = ed(r"a+\frac{b}{c}");
    e.set_selection(pos(&[(2, 0)], 0), pos(&[], 1));
    e.run(&Command::DeleteBackward);
    assert_eq!(e.tex(), "a");
    // Delete: into a part from the left
    let mut e = ed(r"\frac{a}{b}");
    e.set_selection(pos(&[], 0), pos(&[], 0));
    e.run(&Command::DeleteForward);
    assert_eq!(*e.caret(), pos(&[(0, 0)], 0));
    e.run(&Command::DeleteForward);
    assert_eq!(e.tex(), r"\frac{}{b}");
}

// ---- commands, undo, redo --------------------------------------------------------------

#[test]
fn commands_with_undo_and_redo() {
    let mut e = Editor::default();
    assert!(!e.state().can_undo);
    e.run(&Command::Matrix { rows: 2, cols: 2 });
    assert_eq!(e.state().structure, Structure::Matrix);
    e.type_text("a");
    e.run(&Command::AddRow);
    e.run(&Command::AddColumn);
    let st = e.state();
    assert_eq!((st.rows, st.cols, st.row, st.col), (3, 3, 1, 1));
    assert_eq!(e.tex(), r"\begin{pmatrix}a &  &  \\  &  &  \\  &  & \end{pmatrix}");
    e.run(&Command::RemoveColumn);
    e.run(&Command::RemoveRow);
    assert_eq!((e.state().rows, e.state().cols), (2, 2));
    let full = e.tex();
    // each command is one step back
    for _ in 0..4 {
        assert!(e.run(&Command::Undo));
    }
    assert_eq!(e.tex(), r"\begin{pmatrix}a &  \\  & \end{pmatrix}");
    assert!(e.run(&Command::Undo), "the typing");
    assert!(e.run(&Command::Undo), "the matrix");
    assert_eq!(e.tex(), "");
    assert!(!e.run(&Command::Undo));
    for _ in 0..6 {
        assert!(e.run(&Command::Redo));
    }
    assert_eq!(e.tex(), full);
    assert!(!e.state().can_redo);
    // typing joins one step; a template ends it
    let mut e = typed("abc");
    e.type_text("/");
    e.type_text("de");
    e.run(&Command::Undo);
    assert_eq!(e.tex(), r"\frac{abc}{}");
    e.run(&Command::Undo);
    assert_eq!(e.tex(), "abc");
    e.run(&Command::Undo);
    assert_eq!(e.tex(), "");
    // the other templates around a selection
    let mut e = typed("ab");
    e.run(&Command::SelectAll);
    e.run(&Command::SquareRoot);
    assert_eq!(e.tex(), r"\sqrt{ab}");
    e.run(&Command::SelectAll);
    e.run(&Command::Parentheses);
    e.run(&Command::SelectAll);
    e.run(&Command::Superscript);
    e.type_text("2");
    assert_eq!(e.tex(), r"\left(\sqrt{ab}\right)^2");
    let mut e = typed("x");
    e.run(&Command::Root);
    e.type_text("3");
    assert_eq!(e.tex(), r"x\sqrt[3]{}");
    e.run(&Command::InsertSymbol("alpha".into()));
    e.run(&Command::InsertSymbol("≤".into()));
    assert_eq!(e.tex(), r"x\sqrt[3\alpha\leq]{}");
    let mut e = Editor::default();
    e.run(&Command::Subscript);
    e.type_text("n");
    assert_eq!(e.tex(), "{}_n");
    e.run(&Command::SetMathml("<math><mi>y</mi></math>".into()));
    assert_eq!(e.tex(), "y");
    e.run(&Command::Undo);
    assert_eq!(e.tex(), "{}_n", "SetMathml is a step too");
}

// ---- the clipboard, MathML -------------------------------------------------------------

#[test]
fn the_clipboard_goes_round() {
    let mut e = ed(r"\frac{1}{x}+\sqrt{2}");
    e.run(&Command::SelectAll);
    let (text, html) = e.copy().unwrap();
    assert_eq!(text, r"\frac{1}{x}+\sqrt{2}");
    assert!(html.starts_with("<math") && html.contains("<mfrac>"));
    // a paste of either form gives the same formula
    for clip in [&text, &html] {
        let mut f = typed("y=");
        assert!(f.paste(clip));
        assert_eq!(f.tex(), r"y=\frac{1}{x}+\sqrt{2}", "{clip}");
    }
    // a part of the formula
    e.set_selection(pos(&[], 0), pos(&[], 1));
    assert_eq!(e.copy().unwrap().0, r"\frac{1}{x}");
    // a cut takes it away
    assert!(e.cut());
    assert_eq!(e.tex(), r"+\sqrt{2}");
    // text that is no formula is typed
    let mut f = Editor::default();
    f.paste("a+{");
    assert_eq!(f.tex(), r"a+\left\{\right\}");
}

#[test]
fn mathml_goes_out_and_comes_back_the_same() {
    let sources = [
        r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"\sum_{i=1}^{n} i^2 = \frac{n(n+1)(2n+1)}{6}",
        r"\int_0^1 x\,dx",
        r"\begin{pmatrix}1 & 0 \\ 0 & 1\end{pmatrix}",
        r"\left[\sqrt[3]{x_1}\right]",
        r"\hat{a}+\overline{b}",
        r"\mathbf{v}\cdot\Gamma",
        r"\lim_{x\to 0}\frac{\sin x}{x}=1",
        r"3.14",
    ];
    for src in sources {
        let e = ed(src);
        let back = Editor::new(mathml::parse(&e.mathml(false)).unwrap());
        assert_eq!(back.mathml(false), e.mathml(false), "{src}");
        // (MathML writes lengths to 3 places: from there on the tree is the same)
        let again = normalize(mathml::parse(&back.mathml(false)).unwrap());
        assert_eq!(&again, back.tree(), "{src}");
        // the linear form too: it reads back as the same text
        let tex_back = Editor::new(tex::parse(&e.tex()).unwrap());
        assert_eq!(tex_back.tex(), e.tex(), "{src}");
    }
}

#[test]
fn the_normal_form_has_rows_to_type_into() {
    let e = ed(r"\frac{a}{b}");
    let Node::Row(items) = e.tree() else { panic!() };
    assert!(slot(&items[0], 0).is_some() && slot(&items[0], 1).is_some());
    // fences around everything are fences, not a row
    let e = ed(r"\left(a\right)+\left(b\right)");
    assert_eq!(e.row(&[]).len(), 3);
    // the screen reader's words for the place of the caret
    let mut e = ed(r"\frac{1}{2}");
    e.set_selection(pos(&[(0, 1)], 1), pos(&[(0, 1)], 1));
    assert_eq!(e.describe(), "in the denominator, after 2");
}

#[test]
fn a_composition_has_a_caret_place() {
    let mut e = Editor::default();
    e.set_preedit("al");
    let g = geo(&e);
    let (x, top, bottom) = g.caret(e.caret()).unwrap();
    assert!(x.is_finite() && x > 0.0 && top < bottom, "{x} {top} {bottom}");
    let mut e = typed("1/2");
    e.set_preedit("x");
    let g = geo(&e);
    assert!(g.caret(e.caret()).unwrap().0.is_finite());
}
