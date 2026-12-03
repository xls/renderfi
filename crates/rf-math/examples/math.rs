//! A formula sheet (dark and light) as PNGs, and how long formulas take:
//! the first layout, a redraw, an edit. The regions are the code of
//! docs/guide/math.md; the tests of the crate run them (tests/sheet.rs).
//!
//!   cargo run --release -p rf-math --example math   # -> out/math-*.png

use renderfi::{Clip, Font, Ui};
use rf_math::edit::{Command, Structure};
use rf_math::{Item, Metrics};
use renderfi::time::Instant;

// region: register
/// A UI that can show formulas. `register` adds the `math` type and the
/// bundled math font (Latin Modern Math). Call it once per `Ui`.
pub fn ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    rf_math::register(&mut ui).expect("the math type");
    ui
}
// endregion

// region: page
/// TeX in an attribute, MathML as content, and formulas in a line of text.
pub const PAGE: &str = r##"
<box class="page">
  <style>
    .page { flex-direction: column; gap: 10; padding: 16; background-color: #ffffff; color: #1a1a1a; font-size: 18; user-select: text }
    .note { font-size: 14 }
    .note math { font-size: 15; color: #0b57d0 }
  </style>
  <math id="quadratic" display="block" tex="x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"/>
  <math id="series" display="block">
    <munderover><mo>&#x2211;</mo><mrow><mi>n</mi><mo>=</mo><mn>0</mn></mrow><mi>&#x221E;</mi></munderover>
    <mfrac><msup><mi>x</mi><mi>n</mi></msup><mrow><mi>n</mi><mo>!</mo></mrow></mfrac>
    <mo>=</mo>
    <msup><mi>e</mi><mi>x</mi></msup>
  </math>
  <text class="note">Inline: the area is <math id="area" tex="A = \pi r^2"/> and the sum
    <math tex="\sum_{i=1}^n i = \tfrac{n(n+1)}{2}"/> stays in the line.</text>
</box>"##;
// endregion

// region: edit
/// Change a formula from code: only this formula is parsed and laid out
/// again. Returns its spoken text (what a screen reader says).
pub fn set_radius_formula(ui: &mut Ui, tex: &str) -> String {
    let area = ui.find("area").expect("the node");
    ui.set(area, "tex", tex).expect("tex is a property of math");
    ui.update(640.0, 240.0);
    ui.accessible_name(area)
}
// endregion

// region: copy
/// The formulas of this page can be selected: `user-select: text` on the
/// page opts in (the HTML preset sets it on `:root`). A press selects a
/// formula as a whole, a drag selects it with the text around it. Ctrl+C
/// copies by itself. An app that serves the clipboard itself asks for the
/// selection: a formula alone gives its source as text (TeX) and MathML
/// as HTML.
pub fn copy(ui: &mut Ui) -> Option<Clip> {
    ui.copy_selection()
}
// endregion

// region: own-font
/// Use the app's own math font (any OpenType font with a MATH table, for
/// example STIX Two Math) instead of the bundled one. With the Cargo
/// feature `bundled-font` turned off, no font is built into the program.
pub fn ui_with_font(font_file: Vec<u8>) -> Result<Ui, String> {
    let font = Font::from_bytes(font_file).map_err(|e| format!("{e:?}"))?;
    if font.math().is_none() {
        return Err("the font has no MATH table".into());
    }
    let mut ui = Ui::with_threads(1);
    let id = ui.fonts_mut().add(font);
    rf_math::register_with_font(&mut ui, id).map_err(|e| e.to_string())?;
    Ok(ui)
}
// endregion

// region: engine
/// The layout engine without a UI: TeX (or MathML) to a tree, the tree to
/// glyphs and rules. Returns (width, height above the baseline, depth
/// below it, glyphs) at a font size.
pub fn measure(tex: &str, font_size: f32) -> Result<(f32, f32, f32, usize), rf_math::ParseError> {
    let tree = rf_math::tex::parse(tex)?;
    let mut fonts = renderfi::FontCollection::new();
    let font = fonts.add(rf_math::bundled_font());
    let layout = rf_math::layout(&tree, &fonts, font, font_size, true, &mut Metrics::default());
    let glyphs = layout.items.iter().filter(|i| matches!(i, Item::Glyph { .. })).count();
    Ok((layout.width, layout.ascent, layout.descent, glyphs))
}
// endregion

// region: editor
/// An equation editor: `editable` on a formula, a toolbar of boxes with
/// `on-click` (with rf-widgets: buttons), and the formula bound to a
/// signal as MathML.
pub const EDITOR: &str = r##"
<box class="editor">
  <style>
    .editor { flex-direction: column; gap: 8; padding: 16; background-color: #ffffff; color: #1a1a1a }
    .tools { flex-direction: row; gap: 4 }
    .tool { padding: 4 8; border-width: 1; border-color: #c0c4cc; border-radius: 4 }
    .tool.on { background-color: #0b57d0; color: #ffffff }
    .eq { font-size: 28; padding: 12; border-width: 1; border-color: #c0c4cc; border-radius: 6 }
  </style>
  <box class="tools">
    <box class="tool" id="frac" on-click="eq.frac"><text>a/b</text></box>
    <box class="tool" id="sqrt" on-click="eq.sqrt"><text>√</text></box>
    <box class="tool" id="matrix" on-click="eq.matrix"><text>Matrix</text></box>
    <box class="tool" id="undo" on-click="eq.undo"><text>Undo</text></box>
  </box>
  <math id="eq" class="eq" editable="true" display="block" text={bind note.formula} on-input="eq.input" on-selectionchange="eq.moved"/>
</box>"##;
// endregion

// region: editor-toolbar
/// A toolbar button: one command on the formula, like `execCommand`. The
/// button took the focus, so the formula gets it back.
pub fn on_editor_action(ui: &mut Ui, name: &str) {
    let Some(eq) = ui.find("eq") else { return };
    let command = match name {
        "eq.frac" => Command::Fraction,
        "eq.sqrt" => Command::SquareRoot,
        "eq.matrix" => Command::Matrix { rows: 2, cols: 2 },
        "eq.undo" => Command::Undo,
        // the formula changed or the caret moved: the toolbar follows
        "eq.input" | "eq.moved" => return sync_editor_toolbar(ui, eq),
        _ => return,
    };
    rf_math::edit(ui, eq, &command);
    ui.focus(Some(eq));
    sync_editor_toolbar(ui, eq);
}

/// The buttons show where the caret is (in a fraction? in a matrix?).
pub fn sync_editor_toolbar(ui: &mut Ui, eq: renderfi::NodeId) {
    let Some(state) = rf_math::edit_state(ui, eq) else { return };
    for (id, on) in [("frac", state.structure == Structure::Fraction), ("matrix", state.structure == Structure::Matrix)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set_class(n, "on", on);
        }
    }
    if let Some(n) = ui.find("undo") {
        let _ = ui.set(n, "disabled", !state.can_undo);
    }
}
// endregion

/// The editor of the guide, run: type a formula, use the toolbar, and
/// return the signal (MathML) and the linear form (TeX).
pub fn editor() -> (String, String) {
    let mut ui = ui();
    ui.set_data("note.formula", "<math><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></math>");
    let root = ui.load_markup(EDITOR).expect("markup");
    ui.set_root(root).unwrap();
    ui.update(640.0, 240.0);
    let eq = ui.find("eq").unwrap();
    ui.focus(Some(eq));
    let typ = |ui: &mut Ui, text: &str| {
        for c in text.chars() {
            for a in ui.input(renderfi::Input::Text(c.to_string())) {
                on_editor_action(ui, &a.name);
            }
            ui.update(640.0, 240.0);
        }
    };
    // typed: a sign and a number; the toolbar: a fraction of the number
    typ(&mut ui, "+1");
    on_editor_action(&mut ui, "eq.frac");
    typ(&mut ui, "2");
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/math-editor.png", &renderfi::ImageOptions::new(640, 240)).expect("png");
    let mathml = ui.data("note.formula").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let tex = rf_math::with_editor(&mut ui, eq, |e, _| e.tex()).unwrap_or_default();
    (mathml, tex)
}

/// The formulas of the sheet: a title and TeX.
pub const FORMULAS: &[(&str, &str)] = &[
    ("Quadratic formula", r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"),
    ("Sum with limits", r"\sum_{k=1}^{n} k^2 = \frac{n(n+1)(2n+1)}{6}"),
    ("Integrals", r"\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi} \qquad \oint_C \mathbf{F}\cdot d\mathbf{r} = \iint_S (\nabla\times\mathbf{F})\cdot d\mathbf{S}"),
    ("Product and limit", r"\prod_{i=1}^{n} \left(1 + \frac{1}{i}\right) = n + 1 \qquad \lim_{x \to 0} \frac{\sin x}{x} = 1"),
    ("Matrices", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix} \begin{bmatrix} 1 & 0 & 0 \\ 0 & 1 & 0 \\ 0 & 0 & 1 \end{bmatrix} = \begin{vmatrix} x & y \\ z & w \end{vmatrix}"),
    ("Nested roots", r"\sqrt{1 + \sqrt{1 + \sqrt{1 + \sqrt{1 + x}}}} \qquad \sqrt[3]{\frac{a}{b}} \qquad \sqrt[n]{x^n + y^n}"),
    ("Tall brackets", r"\left( \frac{\frac{a}{b} + \frac{c}{d}}{\frac{e}{f}} \right)^{2} \left[ \sum_{i=0}^{\infty} \left\{ \frac{x^i}{i!} \right\} \right] \left\langle \psi \middle| \hat{H} \middle| \phi \right\rangle \left. \begin{matrix} 1 \\ 2 \\ 3 \\ 4 \\ 5 \end{matrix} \right\}"),
    ("Accents", r"\hat{a} \; \bar{x} \; \vec{v} \; \tilde{n} \; \dot{x} \; \ddot{y} \; \hat{A} \; \widehat{abc} \; \overline{AB} \; \underline{xy} \; \overrightarrow{PQ} \; \overbrace{a + b + c}^{n} \; \underbrace{x + y}_{2}"),
    ("Alphabets", r"\mathbb{R} \subset \mathbb{C}, \; \mathcal{L}\{f\}, \; \mathbf{v} \cdot \mathbf{w}, \; \mathfrak{g}, \; \mathrm{d}x, \; \mathsf{A}, \; \mathtt{x}, \; \alpha\beta\gamma\,\Gamma\Delta\Omega"),
    ("Aligned and cases", r"\begin{aligned} (a+b)^2 &= a^2 + 2ab + b^2 \\ (a-b)^2 &= a^2 - 2ab + b^2 \end{aligned} \qquad f(x) = \begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{otherwise} \end{cases}"),
    ("Scripts, operators and arrows", r"x_i^2 + y_{i+1}^{n-1} \quad e^{i\pi} + 1 = 0 \quad f'(x) \quad \binom{n}{k} \quad {}^{14}_{6}\mathrm{C} \quad A \xrightarrow{f} B \quad a \le b \ne c \Rightarrow d \in S \quad \sin^2\theta + \cos^2\theta = 1"),
];

const STYLE: &str = r#"
.sheet { flex-direction: column; padding: 16; gap: 6; background-color: var(--rf-bg); color: var(--rf-fg); font-size: 18 }
.title { font-size: 11; color: var(--rf-muted) }
.inline { font-size: 14; line-height: 1.7 }
.inline math { font-size: 16 }
.dark { --rf-bg: #17181b; --rf-fg: #e6e6e6; --rf-muted: #8a8f98 }
.light { --rf-bg: #ffffff; --rf-fg: #111111; --rf-muted: #666a70 }
"#;

/// The sheet as markup: the formulas in display style, a paragraph with
/// inline math (TeX and MathML), and a line of MathML elements.
pub fn sheet(theme: &str) -> String {
    let mut m = format!("<box class=\"sheet {theme}\"><style>{STYLE}</style>");
    for (i, (title, tex)) in FORMULAS.iter().enumerate() {
        let tex = tex.replace('&', "&amp;");
        m.push_str(&format!("<text class=\"title\">{title}</text><math id=\"f{i}\" display=\"block\" tex=\"{tex}\"/>"));
    }
    m.push_str(
        r##"<text class="title">Inline math in a paragraph</text>
<text class="inline">The roots of <math tex="ax^2 + bx + c = 0"/> are <math tex="x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}"/>, so the
sum <math tex="\sum_{i=1}^n i"/> stays on the line, <math><msup><mi>e</mi><mrow><mi>i</mi><mi>π</mi></mrow></msup><mo>=</mo><mrow><mo>−</mo><mn>1</mn></mrow></math> is MathML,
and <math tex="\int_0^1 x\,dx = \tfrac12"/> sits on the baseline of the words around it, like <math tex="x_g"/> and <math tex="y^2"/>.</text>
<text class="title">MathML</text>
<math display="block"><mrow><munderover><mo>∑</mo><mrow><mi>n</mi><mo>=</mo><mn>0</mn></mrow><mi>∞</mi></munderover><mfrac><msup><mi>x</mi><mi>n</mi></msup><mrow><mi>n</mi><mo>!</mo></mrow></mfrac><mo>=</mo><msup><mi>e</mi><mi>x</mi></msup><mspace width="2em"/><mroot><mi>x</mi><mn>3</mn></mroot><mo>+</mo><mmultiscripts><mi>X</mi><mn>1</mn><mn>2</mn><mprescripts/><mn>3</mn><mn>4</mn></mmultiscripts><mspace width="1em"/><menclose notation="box"><mi>a</mi><mo>+</mo><mi>b</mi></menclose><mspace width="1em"/><menclose notation="updiagonalstrike"><mn>12</mn></menclose><mspace width="1em"/><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr><mtr><mtd><mn>3</mn></mtd><mtd><mn>4</mn></mtd></mtr></mtable><mspace width="1em"/><mover><mi>x</mi><mo>¯</mo></mover><mo>+</mo><mstyle mathcolor="#d04040"><mi>y</mi></mstyle><mspace width="1em"/><merror><mtext>merror</mtext></merror></mrow></math>"##,
    );
    m.push_str("</box>");
    m
}

/// The size the sheet is rendered at.
pub const SHEET_SIZE: (f32, f32) = (900.0, 1080.0);

/// A UI that shows the sheet.
pub fn sheet_ui(theme: &str) -> Ui {
    let mut ui = ui();
    let root = ui.load_markup(&sheet(theme)).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(SHEET_SIZE.0, SHEET_SIZE.1);
    ui
}

/// How long the sheet takes, in microseconds.
#[derive(Clone, Copy, Debug)]
pub struct Timings {
    /// Formulas on the sheet.
    pub formulas: usize,
    /// `rf_math::register`: the type and the font (its tables are located, nothing is copied).
    pub register: f64,
    /// TeX to a tree, per formula.
    pub parse: f64,
    /// A tree to glyphs, per formula: the first time (glyph outlines are
    /// read for their ink boxes) and again (the boxes are kept).
    pub layout_first: f64,
    pub layout_again: f64,
    /// The whole sheet in a UI: load the markup, the first update (parse,
    /// styles, layout), the first display list (every formula is painted).
    pub load: f64,
    pub first_update: f64,
    pub first_list: f64,
    /// A frame with nothing new: update and display list.
    pub idle: f64,
    /// A frame where something else changed (a new display list): the
    /// formulas are shown again from their kept drawings.
    pub redraw: f64,
    /// One formula edited: update and display list.
    pub edit: f64,
    /// Formulas painted in the redraw and in the edit frame.
    pub painted: (u32, u32),
}

fn micros(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e6
}

/// The best of `n` runs of `f`, in microseconds.
fn best(n: usize, mut f: impl FnMut()) -> f64 {
    (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            micros(t)
        })
        .fold(f64::MAX, f64::min)
}

pub fn timings() -> Timings {
    let n = FORMULAS.len() as f64;
    let register = (0..20)
        .map(|_| {
            let mut ui = Ui::with_threads(1);
            let t = Instant::now();
            rf_math::register(&mut ui).unwrap();
            micros(t)
        })
        .fold(f64::MAX, f64::min);
    // the engine alone
    let parse = best(50, || FORMULAS.iter().for_each(|f| drop(std::hint::black_box(rf_math::tex::parse(f.1))))) / n;
    let trees: Vec<_> = FORMULAS.iter().map(|f| rf_math::tex::parse(f.1).unwrap()).collect();
    let mut fonts = renderfi::FontCollection::new();
    let font = fonts.add(rf_math::bundled_font());
    let lay = |metrics: &mut Metrics| trees.iter().for_each(|t| drop(std::hint::black_box(rf_math::layout(t, &fonts, font, 18.0, true, metrics))));
    let layout_first = best(20, || lay(&mut Metrics::default())) / n;
    let mut metrics = Metrics::default();
    lay(&mut metrics);
    let layout_again = best(50, || lay(&mut metrics)) / n;

    // in a UI
    let mut ui = ui();
    let markup = sheet("light");
    let t = Instant::now();
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    let load = micros(t);
    let (w, h) = SHEET_SIZE;
    let t = Instant::now();
    ui.update(w, h);
    let first_update = micros(t);
    let t = Instant::now();
    ui.display_list();
    let first_list = micros(t);
    let frame = |ui: &mut Ui| {
        let t = Instant::now();
        ui.update(w, h);
        ui.display_list();
        micros(t)
    };
    let idle = (0..20).map(|_| frame(&mut ui)).fold(f64::MAX, f64::min);
    let nodes: Vec<_> = (0..FORMULAS.len()).map(|i| ui.find(&format!("f{i}")).unwrap()).collect();
    let paints = |ui: &Ui| nodes.iter().map(|&n| ui.native_stats(n).unwrap().paints).sum::<u32>();
    // something else changes: the frame needs a new display list
    let title = ui.context().node(root).unwrap().children[0];
    let before = paints(&ui);
    let mut redraw = f64::MAX;
    for i in 0..20 {
        ui.set_style(title, if i % 2 == 0 { "color: #ff0000" } else { "color: #00ff00" }).unwrap();
        redraw = redraw.min(frame(&mut ui));
    }
    let redraw_paints = paints(&ui) - before;
    let before = paints(&ui);
    let mut edit = f64::MAX;
    for i in 0..20 {
        ui.set(nodes[0], "tex", format!(r"x = \frac{{-b \pm \sqrt{{b^2 - 4ac}}}}{{{}a}}", i + 3)).unwrap();
        edit = edit.min(frame(&mut ui));
    }
    let edit_paints = (paints(&ui) - before) / 20;
    Timings { formulas: FORMULAS.len(), register, parse, layout_first, layout_again, load, first_update, first_list, idle, redraw, edit, painted: (redraw_paints, edit_paints) }
}

/// The code of the guide, run: returns what the guide says it gives.
pub fn guide() -> (String, Option<Clip>, (f32, f32, f32, usize)) {
    let mut ui = ui();
    let root = ui.load_markup(PAGE).expect("markup");
    ui.set_root(root).unwrap();
    ui.update(640.0, 240.0);
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/math.png", &renderfi::ImageOptions::new(640, 240)).expect("png");
    assert!(ui.take_warnings().is_empty());
    let spoken = set_radius_formula(&mut ui, r"A = \frac{\pi d^2}{4}");
    // a press on the formula selects it
    let r = ui.layout(ui.find("quadratic").unwrap()).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    ui.input(renderfi::Input::PointerMove { x, y });
    ui.input(renderfi::Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: Default::default() });
    ui.input(renderfi::Input::PointerUp { x, y, button: renderfi::PointerButton::Primary });
    let clip = copy(&mut ui);
    (spoken, clip, measure(r"\frac{a}{b}", 20.0).expect("TeX"))
}

#[allow(dead_code)]
fn main() {
    std::fs::create_dir_all("out").unwrap();
    for theme in ["dark", "light"] {
        let mut ui = sheet_ui(theme);
        let path = format!("out/math-{theme}.png");
        ui.render_to_image(&path, &renderfi::ImageOptions::new(SHEET_SIZE.0 as u32, SHEET_SIZE.1 as u32)).unwrap();
        for w in ui.take_warnings() {
            eprintln!("warning: {w}");
        }
        println!("{path}");
    }
    let (spoken, clip, size) = guide();
    println!("spoken: {spoken}\ncopied: {clip:?}\nmeasured: {size:?}");
    let t = timings();
    println!("\n{} formulas in display style, 18 px (microseconds):", t.formulas);
    println!("  register the type and the font      {:8.1}", t.register);
    println!("  parse TeX, per formula              {:8.1}", t.parse);
    println!("  layout, per formula, first time     {:8.1}", t.layout_first);
    println!("  layout, per formula, again          {:8.1}", t.layout_again);
    println!("the sheet in a UI ({} math nodes with the inline ones):", t.formulas + 8);
    println!("  load the markup                     {:8.1}", t.load);
    println!("  first update (parse, style, layout) {:8.1}", t.first_update);
    println!("  first display list (all painted)    {:8.1}", t.first_list);
    println!("  frame with nothing new              {:8.1}", t.idle);
    println!("  redraw (new display list)           {:8.1}   formulas painted: {}", t.redraw, t.painted.0);
    println!("  one formula edited                  {:8.1}   formulas painted: {}", t.edit, t.painted.1);
}
