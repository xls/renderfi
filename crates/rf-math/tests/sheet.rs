//! Goldens of a formula sheet, dark and light.
//!
//! The pictures go to `out/math/` for a look. `RF_BLESS=1` stores new
//! goldens (`rf_testkit::Golden`).

use renderfi::Ui;
use rf_testkit::{Golden, TestApp};
use std::path::PathBuf;

/// The formulas of the sheet: a title and TeX.
const FORMULAS: &[(&str, &str)] = &[
    ("Quadratic formula", r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"),
    ("Sum with limits", r"\sum_{k=1}^{n} k^2 = \frac{n(n+1)(2n+1)}{6}"),
    ("Integral", r"\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi} \qquad \oint_C \mathbf{F}\cdot d\mathbf{r} = \iint_S (\nabla\times\mathbf{F})\cdot d\mathbf{S}"),
    ("Product and limit", r"\prod_{i=1}^{n} \left(1 + \frac{1}{i}\right) = n + 1 \qquad \lim_{x \to 0} \frac{\sin x}{x} = 1"),
    ("Matrices", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix} \begin{bmatrix} 1 & 0 & 0 \\ 0 & 1 & 0 \\ 0 & 0 & 1 \end{bmatrix} = \begin{vmatrix} x & y \\ z & w \end{vmatrix}"),
    ("Nested roots", r"\sqrt{1 + \sqrt{1 + \sqrt{1 + \sqrt{1 + x}}}} \qquad \sqrt[3]{\frac{a}{b}} \qquad \sqrt[n]{x^n + y^n}"),
    ("Tall brackets", r"\left( \frac{\frac{a}{b} + \frac{c}{d}}{\frac{e}{f}} \right)^{2} \left[ \sum_{i=0}^{\infty} \left\{ \frac{x^i}{i!} \right\} \right] \left\langle \psi \middle| \hat{H} \middle| \phi \right\rangle"),
    ("Accents", r"\hat{a} \; \bar{x} \; \vec{v} \; \tilde{n} \; \dot{x} \; \ddot{y} \; \widehat{abc} \; \overline{AB} \; \underline{xy} \; \overrightarrow{PQ} \; \overbrace{a + b + c}^{n} \; \underbrace{x + y}_{2}"),
    ("Alphabets", r"\mathbb{R} \subset \mathbb{C}, \; \mathcal{L}\{f\}, \; \mathbf{v} \cdot \mathbf{w}, \; \mathfrak{g}, \; \mathrm{d}x, \; \mathsf{A}, \; \mathtt{x}, \; \alpha\beta\gamma\,\Gamma\Delta\Omega"),
    ("Aligned", r"\begin{aligned} (a+b)^2 &= a^2 + 2ab + b^2 \\ (a-b)^2 &= a^2 - 2ab + b^2 \end{aligned} \qquad f(x) = \begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{otherwise} \end{cases}"),
    ("Scripts", r"x_i^2 + y_{i+1}^{n-1} \quad e^{i\pi} + 1 = 0 \quad a_{b_{c}} \quad f'(x) \quad \binom{n}{k} \quad {}^{14}_{6}\mathrm{C} \quad \xrightarrow{f} \quad A \stackrel{?}{=} B"),
];

const STYLE: &str = r#"
.sheet { flex-direction: column; padding: 16; gap: 6; background-color: var(--bg); color: var(--fg); font-size: 18 }
.title { font-size: 11; color: var(--muted) }
.inline { font-size: 14; line-height: 1.6 }
.dark { --bg: #17181b; --fg: #e6e6e6; --muted: #8a8f98 }
.light { --bg: #ffffff; --fg: #111111; --muted: #666a70 }
"#;

/// The sheet as markup: the formulas in display style, then a paragraph
/// with inline math (TeX and MathML).
fn sheet(theme: &str) -> String {
    let mut m = format!("<box class=\"sheet {theme}\"><style>{STYLE}</style>");
    for (title, tex) in FORMULAS {
        let tex = tex.replace('&', "&amp;");
        m.push_str(&format!("<text class=\"title\">{title}</text><math display=\"block\" tex=\"{tex}\"/>"));
    }
    m.push_str(
        r#"<text class="title">Inline math in a paragraph</text>
<text class="inline">The roots of <math tex="ax^2 + bx + c = 0"/> are <math tex="x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}"/>, so the
sum <math tex="\sum_{i=1}^n i"/> stays on the line, <math><msup><mi>e</mi><mrow><mi>i</mi><mi>π</mi></mrow></msup><mo>=</mo><mo>−</mo><mn>1</mn></math> is MathML,
and <math tex="\int_0^1 x\,dx = \tfrac12"/> sits on the baseline of the words around it, like <math tex="x_g"/> and <math tex="y^2"/>.</text>
<text class="title">MathML</text>
<math display="block"><mrow><munderover><mo>∑</mo><mrow><mi>n</mi><mo>=</mo><mn>0</mn></mrow><mi>∞</mi></munderover><mfrac><msup><mi>x</mi><mi>n</mi></msup><mrow><mi>n</mi><mo>!</mo></mrow></mfrac><mo>=</mo><msup><mi>e</mi><mi>x</mi></msup><mspace width="2em"/><mroot><mi>x</mi><mn>3</mn></mroot><mo>+</mo><mmultiscripts><mi>X</mi><mn>1</mn><mn>2</mn><mprescripts/><mn>3</mn><mn>4</mn></mmultiscripts><mspace width="1em"/><menclose notation="box"><mi>a</mi><mo>+</mo><mi>b</mi></menclose><mspace width="1em"/><menclose notation="updiagonalstrike"><mn>12</mn></menclose><mspace width="1em"/><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr><mtr><mtd><mn>3</mn></mtd><mtd><mn>4</mn></mtd></mtr></mtable></mrow></math>"#,
    );
    m.push_str("</box>");
    m
}

fn open(theme: &str, size: (f32, f32)) -> TestApp<()> {
    let mut ui = Ui::with_threads(1);
    rf_math::register(&mut ui).unwrap();
    let root = ui.load_markup(&sheet(theme)).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    TestApp::new(ui, (), size)
}

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

fn check(name: &str, theme: &str) {
    let mut app = open(theme, (900.0, 1180.0));
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/math");
    std::fs::create_dir_all(&out).unwrap();
    app.save_png(&out.join(format!("{name}.png")));
    app.expect_golden(&golden(), name);
    app.expect_no_problems();
}

#[test]
fn formula_sheet_dark() {
    check("math-sheet-dark", "dark");
}

#[test]
fn formula_sheet_light() {
    check("math-sheet-light", "light");
}
