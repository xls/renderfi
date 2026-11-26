//! The `math` node in a UI: markup, inline baseline, caching, styles,
//! selection and copy, accessibility. No test touches the real clipboard:
//! `copy_selection` only returns what an app would put there.

use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui, Value};
use rf_math::{Item, MathStats, MathWidget};

fn ui(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    rf_math::register(&mut ui).unwrap();
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    ui
}

fn node(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no node {id}"))
}

fn stats(ui: &mut Ui, id: &str) -> MathStats {
    rf_math::stats(ui, node(ui, id)).unwrap()
}

/// (width, ascent, descent, glyph count) of the formula of a node.
fn shape(ui: &mut Ui, id: &str) -> (f32, f32, f32, usize) {
    let n = node(ui, id);
    ui.with_native::<MathWidget, _>(n, |w, _| {
        let l = w.layout().expect("laid out");
        (l.width, l.ascent, l.descent, l.items.iter().filter(|i| matches!(i, Item::Glyph { .. })).count())
    })
    .unwrap()
}

fn click(ui: &mut Ui, id: &str) -> Vec<renderfi::Action> {
    let r = ui.layout(node(ui, id)).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerMove { x, y });
    actions.extend(ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }));
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    ui.update(600.0, 400.0);
    actions
}

const FRACTION_ML: &str = "<mfrac><mi>a</mi><mi>b</mi></mfrac>";

#[test]
fn markup_takes_mathml_children_or_tex() {
    let mut ui = ui(&format!(
        r#"<box style="flex-direction: column; font-size: 20">
             <math id="ml">{FRACTION_ML}</math>
             <math id="tex" tex="\frac{{a}}{{b}}"/>
             <math id="entity"><mi>&alpha;</mi><mo>&#x2264;</mo><mn>1</mn></math>
             <math id="empty"/>
           </box>"#
    ));
    // the same formula both ways
    assert_eq!(shape(&mut ui, "ml"), shape(&mut ui, "tex"));
    let n = node(&ui, "ml");
    assert_eq!(ui.get(n, "text").unwrap().as_str(), Some(FRACTION_ML), "the MathML is the node's text, as written");
    assert_eq!(ui.accessible_name(node(&ui, "entity")), "alpha is less than or equal to 1");
    assert_eq!(shape(&mut ui, "empty").3, 0);
    // the node is as big as the formula (whole pixels)
    let (w, asc, desc, _) = shape(&mut ui, "tex");
    let r = ui.layout(node(&ui, "tex")).unwrap().content;
    assert_eq!(r.height, asc.ceil() + desc.ceil());
    assert!(r.width >= w.ceil());
    assert!(ui.take_warnings().is_empty());
    // tex set from code replaces the MathML
    ui.set(n, "tex", "x^2").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(shape(&mut ui, "ml").3, 2);
    assert_eq!(ui.accessible_name(n), "x squared");
}

#[test]
fn inline_math_sits_on_the_text_baseline() {
    let mut ui = ui(r#"<text id="t" style="font-size: 16; line-height: 2">Take <math id="a" tex="x"/> and <math id="b" tex="x_g^2"/> and <math id="c" tex="\frac{a}{b}"/> here.</text>"#);
    let t = ui.layout(node(&ui, "t")).unwrap();
    let text = t.text.clone().unwrap();
    assert_eq!(text.lines.len(), 1);
    let line = t.content.y + text.lines[0].baseline;
    for id in ["a", "b", "c"] {
        let n = node(&ui, id);
        let top = ui.layout(n).unwrap().rect.y;
        let baseline = ui.with_native::<MathWidget, _>(n, |w, _| w.baseline_offset()).unwrap();
        // (boxes in text are put on whole pixels, where hinted text is drawn too)
        assert!((top + baseline - line).abs() <= 0.5, "{id}: baseline at {} but the line's is at {line}", top + baseline);
        assert_eq!(top + baseline, line.round());
    }
    // the fraction is centred on the axis: it reaches above and below the line
    let (r, _) = (ui.layout(node(&ui, "c")).unwrap().rect, ());
    assert!(r.y < line - 8.0 && r.y + r.height > line + 4.0, "{r:?}");
    // the size comes from the text around it
    let (w16, ..) = shape(&mut ui, "a");
    let t = node(&ui, "t");
    ui.set_style(t, "font-size: 32").unwrap();
    ui.update(600.0, 400.0);
    let (w32, ..) = shape(&mut ui, "a");
    assert!((w32 - 2.0 * w16).abs() < 0.01);
    // in rich text (spans) it flows the same way
    let mut ui = self::ui(r#"<text id="t" style="font-size: 16">A <b>bold</b> word, <math id="m" tex="e^{i\pi}"/> and <i>more</i>.</text>"#);
    let r = ui.layout(node(&ui, "m")).unwrap().rect;
    assert!(r.width > 10.0 && r.x > 50.0);
    assert!(shape(&mut ui, "m").3 == 3);
}

#[test]
fn display_and_inline_style() {
    let page = |attr: &str, css: &str| {
        let mut ui = ui(&format!(r#"<box id="page" style="flex-direction: column; font-size: 20"><style>{css}</style><math id="m" {attr} tex="\sum_{{i=1}}^{{n}} i"/></box>"#));
        let warnings = ui.take_warnings();
        assert!(warnings.is_empty(), "{warnings:?}");
        (shape(&mut ui, "m"), ui.layout(node(&ui, "m")).unwrap().rect)
    };
    let (inline, _) = page("", "");
    // display style: limits above and below, so narrower and much taller
    let (display, rect) = page(r#"display="block""#, "");
    assert!(display.0 < inline.0 && display.1 + display.2 > 1.8 * (inline.1 + inline.2), "{inline:?} {display:?}");
    assert_eq!(rect.width, 600.0, "a block is as wide as its parent (the formula is centred in it)");
    // math-style: on the node, in its style, or as a variable from a stylesheet
    assert_eq!(page(r#"math-style="normal""#, "").0, display);
    assert_eq!(page(r#"style="math-style: normal""#, "").0, display);
    assert_eq!(page("", "#page { --math-style: normal }").0, display);
    assert_eq!(page("", "math { display: block }").0, display);
    // compact wins over the block
    assert_eq!(page(r#"display="block" math-style="compact""#, "").0, inline);
    assert_eq!(page(r#"display="block""#, "math { --math-style: compact }").0, inline);
    // a block is centred
    let mut ui = ui(r#"<math id="m" display="block" style="font-size: 20; color: #ffffff" tex="x"/>"#);
    let s = ui.render(600, 60, 1.0);
    let lit: Vec<u32> = (0..600).filter(|&x| (0..60).any(|y| s.pixel(x, y) != s.pixel(0, 0))).collect();
    let (left, right) = (*lit.first().unwrap(), *lit.last().unwrap());
    assert!((left + right) as f32 / 2.0 > 290.0 && ((left + right) as f32 / 2.0) < 310.0, "{left}..{right}");
}

#[test]
fn colour_and_font_size_come_from_css() {
    let mut ui = ui(r#"<box id="page" style="font-size: 30; color: #ff0000; background-color: #000000"><math id="m" tex="x + \textcolor{#00ff00}{y}"/></box>"#);
    let s = ui.render(600, 100, 1.0);
    let mut seen = (false, false);
    for y in 0..100 {
        for x in 0..200 {
            let p = s.pixel(x, y);
            let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
            assert_eq!(b, 0, "no blue at {x},{y}: {p:08x}");
            seen.0 |= r > 200 && g < 40;
            seen.1 |= g > 200 && r < 40;
        }
    }
    assert_eq!(seen, (true, true), "the inherited red and the formula's own green");
    // 30 px from the page
    let (w30, ..) = shape(&mut ui, "m");
    let page = node(&ui, "page");
    ui.set_style(page, "font-size: 15").unwrap();
    ui.update(600.0, 400.0);
    assert!((shape(&mut ui, "m").0 * 2.0 - w30).abs() < 0.01);
}

#[test]
fn a_formula_is_laid_out_once_and_its_drawing_is_kept() {
    let mut ui = ui(r#"<box id="page" style="flex-direction: column; font-size: 20; color: #ffffff">
        <math id="a" tex="x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"/>
        <math id="b" tex="\sum_{i=1}^n i"/>
        <box id="other" style="width: 10; height: 10; background-color: #ff0000"/>
    </box>"#);
    ui.render(600, 400, 1.0);
    let one = MathStats { parses: 1, layouts: 1 };
    assert_eq!((stats(&mut ui, "a"), stats(&mut ui, "b")), (one, one));
    let (a, b, other) = (node(&ui, "a"), node(&ui, "b"), node(&ui, "other"));
    assert_eq!(ui.native_stats(a).unwrap().paints, 1);
    // more frames, and a change somewhere else: nothing is laid out or painted again
    for width in [5, 20, 40] {
        ui.set_style(other, &format!("width: {width}")).unwrap();
        ui.update(600.0, 400.0);
        ui.render(600, 400, 1.0);
    }
    assert_eq!((stats(&mut ui, "a"), stats(&mut ui, "b")), (one, one));
    assert_eq!((ui.native_stats(a).unwrap().paints, ui.native_stats(b).unwrap().paints), (1, 1));
    // an edit of one formula lays out that formula only
    ui.set(b, "tex", r"\sum_{i=1}^n i^2").unwrap();
    ui.update(600.0, 400.0);
    ui.render(600, 400, 1.0);
    assert_eq!(stats(&mut ui, "a"), one);
    assert_eq!(stats(&mut ui, "b"), MathStats { parses: 2, layouts: 2 });
    assert_eq!((ui.native_stats(a).unwrap().paints, ui.native_stats(b).unwrap().paints), (1, 2));
    // a new colour paints again but keeps the layout
    let page = node(&ui, "page");
    ui.set_style(page, "color: #00ff00").unwrap();
    ui.update(600.0, 400.0);
    ui.render(600, 400, 1.0);
    assert_eq!(stats(&mut ui, "a"), one);
    assert_eq!(ui.native_stats(a).unwrap().paints, 2);
    // a new font size lays out again
    ui.set_style(page, "font-size: 24").unwrap();
    ui.update(600.0, 400.0);
    ui.render(600, 400, 1.0);
    assert_eq!(stats(&mut ui, "a"), MathStats { parses: 1, layouts: 2 });
    // the same text set again changes nothing
    ui.set(b, "tex", r"\sum_{i=1}^n i^2").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(stats(&mut ui, "b").parses, 2);
}

#[test]
fn a_press_selects_the_formula_and_copy_gives_tex_and_mathml() {
    let mut ui = ui(r#"<box style="flex-direction: column; font-size: 20; color: #ffffff; background-color: #000000">
        <text id="t">Before <math id="m" tex="\frac{a}{b}"/> after, and <math id="ml"><msup><mi>x</mi><mn>2</mn></msup></math>.</text>
        <box id="other" style="width: 50; height: 50"/>
    </box>"#);
    assert_eq!(rf_math::copy_selection(&mut ui), None, "nothing is selected");
    let before = ui.render(600, 400, 1.0).hash();
    // a press anywhere on the formula selects all of it
    click(&mut ui, "m");
    assert_eq!(ui.focused(), Some(node(&ui, "m")));
    assert_ne!(ui.render(600, 400, 1.0).hash(), before, "the selection is drawn");
    let clip = rf_math::copy_selection(&mut ui).expect("the formula");
    assert_eq!(clip.text, r"\frac{a}{b}");
    assert_eq!(clip.html.as_deref(), Some("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mfrac><mi>a</mi><mi>b</mi></mfrac></math>"));
    // Ctrl+C sends the app an action with the source
    let actions = ui.input(Input::Key { key: Key::Char('c'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
    let copy: Vec<_> = actions.iter().filter(|a| &*a.name == rf_math::COPY).collect();
    assert_eq!(copy.len(), 1);
    assert_eq!(copy[0].payload, Value::from(r"\frac{a}{b}"));
    // a formula written as MathML copies as MathML
    click(&mut ui, "ml");
    let clip = rf_math::copy_selection(&mut ui).unwrap();
    assert_eq!(clip.text, "<msup><mi>x</mi><mn>2</mn></msup>");
    assert_eq!(clip.html.as_deref(), Some("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><msup><mi>x</mi><mn>2</mn></msup></math>"));
    // Escape, or a press elsewhere, drops the selection
    ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    ui.update(600.0, 400.0);
    assert_eq!(rf_math::copy_selection(&mut ui), None);
    assert_eq!(ui.render(600, 400, 1.0).hash(), before);
    click(&mut ui, "m");
    click(&mut ui, "other");
    assert_eq!(rf_math::copy_selection(&mut ui), None);
    // Tab does not stop at formulas
    assert!(ui.focus_order(None).is_empty());
}

#[test]
fn screen_readers_get_a_math_role_and_spoken_text() {
    let mut ui = ui(r#"<box style="flex-direction: column">
        <math id="a" tex="\frac{a}{b}"/>
        <math id="b" alttext="the golden ratio" tex="\frac{1+\sqrt5}{2}"/>
        <text>Inline <math id="c" tex="x^2"/>.</text>
    </box>"#);
    let tree = ui.dump_accessibility();
    assert!(tree.contains("math \"fraction a over b end fraction\""), "{tree}");
    assert!(tree.contains("math \"the golden ratio\""), "{tree}");
    assert!(tree.contains("math \"x squared\""), "{tree}");
    let a = node(&ui, "a");
    assert_eq!(ui.get(a, "role").ok().and_then(|v| match v {
        Value::Atom(atom) => ui.context().atom_name(atom),
        _ => None,
    }).as_deref(), Some("math"));
    // the text follows the formula
    ui.set(a, "tex", r"\sqrt{x}").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.accessible_name(a), "square root of x end root");
}

#[test]
fn a_bad_formula_shows_an_error_and_nothing_breaks() {
    let mut ui = ui(r#"<box style="flex-direction: column; font-size: 16; color: #ffffff">
        <math id="tex" tex="\frac{a}{"/>
        <math id="ml"><mi>x</mfrac></math>
        <math id="ok" tex="x"/>
    </box>"#);
    ui.render(600, 400, 1.0);
    assert_eq!(ui.accessible_name(node(&ui, "tex")), "error: missing '}' (at 8)");
    assert_eq!(ui.accessible_name(node(&ui, "ml")), "error: </mfrac> does not close <mi> (at 13)");
    // the message is shown in place, in a box
    let (w, ..) = shape(&mut ui, "tex");
    assert!(w > 100.0);
    assert_eq!(shape(&mut ui, "ok").3, 1);
    // and a fix heals it
    let n = node(&ui, "tex");
    ui.set(n, "tex", r"\frac{a}{b}").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.accessible_name(n), "fraction a over b end fraction");
}

#[test]
fn the_math_font_can_be_chosen() {
    // Latin Modern Math again under another id: an app's own math font
    let mut ui = Ui::with_threads(1);
    let own = ui.fonts_mut().add(rf_math::bundled_font());
    rf_math::register_with_font(&mut ui, own).unwrap();
    rf_math::register(&mut ui).unwrap(); // a second call changes nothing
    let fonts = ui.fonts().len();
    let root = ui
        .load_markup(
            r#"<box id="page" style="flex-direction: column; font-size: 20">
                 <math id="a" tex="x"/>
                 <math id="named" math-font="Latin Modern Math" tex="x"/>
                 <math id="missing" math-font="No Such Font" tex="x"/>
                 <math id="text-font" style="font-family: Noto Sans" tex="x"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.fonts().len(), fonts, "no other font was loaded");
    let font_of = |ui: &mut Ui, id: &str| {
        let n = node(ui, id);
        ui.with_native::<MathWidget, _>(n, |w, _| match w.layout().unwrap().items[0] {
            Item::Glyph { font, .. } => font,
            _ => panic!("a glyph"),
        })
        .unwrap()
    };
    assert_eq!(font_of(&mut ui, "a"), own);
    // a font named by family; one that is missing or has no MATH table falls back
    let family = ui.fonts().match_family("Latin Modern Math", 400, false).expect("the family is known");
    assert_eq!(font_of(&mut ui, "named"), family);
    assert_eq!(font_of(&mut ui, "missing"), own);
    assert_eq!(font_of(&mut ui, "text-font"), own);
    assert!(ui.take_warnings().is_empty());
}
