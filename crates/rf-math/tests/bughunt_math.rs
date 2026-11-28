//! Bug hunt: fuzz tests and small repros for the TeX and MathML parsers
//! and the formula layout.
//! Tests marked `#[ignore = "bug: ..."]` fail because of a real bug.

use renderfi::rf_text::FontCollection;
use rf_math::{Metrics, layout, mathml, speak, tex};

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

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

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

const TEX: &[&str] = &[
    "x", "1", "+", "=", " ", "{", "}", "^", "_", "'", "&", "\\\\", "%", "\n", "\\", "\\frac", "\\sqrt", "\\sqrt[", "]", "[", "\\left", "\\right", "\\middle", "(", ")", ".", "|", "\\{", "\\}", "\\begin{matrix}", "\\end{matrix}", "\\begin{aligned}",
    "\\end{aligned}", "\\begin{cases}", "\\end{cases}", "\\begin{array}{lcr|}", "\\end{array}", "\\begin{", "\\end{", "\\text{", "\\text{a b}", "\\mathbf", "\\mathbb{R}", "\\color{red}", "\\color{#ff", "\\textcolor{blue}", "\\sum", "\\int",
    "\\limits", "\\nolimits", "\\lim", "\\overline", "\\hat", "\\vec", "\\overbrace", "\\underbrace", "\\binom", "\\displaystyle", "\\scriptstyle", "\\quad", "\\hspace{1em}", "\\hspace{-9999999pt}", "\\hspace{1e99em}", "\\hspace{",
    "\\kern", "\\phantom", "\\hphantom", "\\operatorname{", "\\operatorname{sin}", "\\not", "\\alpha", "\\infty", "\\to", "\\unknowncommand", "\\big", "\\Big(", "\\bigl", "\\stackrel", "\\overset", "\\underset", "\\boxed", "\\cancel", "\\tag{1}",
    "é", "\u{1F600}", "\u{0301}", "\u{0}", "\\é", "\\ ", "\\,", "\\!", "\\cfrac", "\\dfrac12", "\\substack{", "\\pmod", "\\bmod", "\\mathrm{d}", "\\hline", "\\cr", "\\genfrac", "\\rule{1pt}{2pt}", "\\mathop", "\\mathrel",
];

fn tex_src(r: &mut Rng, max: usize) -> String {
    (0..r.below(max + 1)).map(|_| *r.pick(TEX)).collect()
}

const ML: &[&str] = &[
    "<math>", "</math>", "<math display=\"block\">", "<mi>", "</mi>", "<mn>", "</mn>", "<mo>", "</mo>", "<mrow>", "</mrow>", "<mfrac>", "</mfrac>", "<msup>", "</msup>", "<msub>", "</msub>", "<msubsup>", "</msubsup>", "<msqrt>", "</msqrt>",
    "<mroot>", "</mroot>", "<munder>", "</munder>", "<mover>", "</mover>", "<munderover>", "</munderover>", "<mtable>", "</mtable>", "<mtr>", "</mtr>", "<mtd>", "</mtd>", "<mtd columnspan=\"99999999\" rowspan=\"0\">", "<mmultiscripts>",
    "</mmultiscripts>", "<mprescripts/>", "<none/>", "<mspace width=\"1em\"/>", "<mspace width=\"-1e30em\" height=\"NaNpx\" depth=\"infpx\"/>", "<mpadded width=\"+200%\" lspace=\"-5em\">", "</mpadded>", "<menclose notation=\"box circle x\">",
    "</menclose>", "<mstyle mathsize=\"0\" displaystyle=\"true\" scriptlevel=\"+99\" mathcolor=\"#12\">", "<mstyle scriptlevel=\"-4294967296\">", "</mstyle>", "<mtext>", "</mtext>", "<merror>", "</merror>", "<mphantom>", "</mphantom>",
    "<mo stretchy=\"true\" minsize=\"1e30em\" maxsize=\"-1em\" lspace=\"NaN\" rspace=\"\">", "<mo largeop=\"true\" movablelimits=\"true\" form=\"x\">", "<mfrac linethickness=\"1e30\" bevelled=\"true\">", "<unknown>", "</unknown>", "<", ">", "/>", "</",
    "&", "&amp;", "&#x1F600;", "&#0;", "&#xD800;", "&#99999999999;", "&alpha;", "&unknown;", "<!--", "-->", "<!-- c -->", "<?xml?>", "<![CDATA[", "]]>", "x", "1", "+", " ", "\n", "(", "é", "\u{0}", "=\"", "\"", "'", "<mi mathvariant=\"bold\">",
    "<mi mathvariant=\"\">", "<mtable columnalign=\"left right x\" rowlines=\"solid\" frame=\"dashed\" columnspacing=\"-1em\">", "<semantics>", "</semantics>", "<annotation>", "</annotation>", "\u{221A}", "\u{2211}", "\u{222B}", "{",
];

fn ml_src(r: &mut Rng, max: usize) -> String {
    (0..r.below(max + 1)).map(|_| *r.pick(ML)).collect()
}

struct Fx {
    fonts: FontCollection,
    font: renderfi::rf_text::FontId,
}

fn fixture() -> Fx {
    let mut fonts = FontCollection::new();
    let font = fonts.add(rf_math::bundled_font());
    Fx { fonts, font }
}

fn use_tree(fx: &Fx, node: &rf_math::Node, r: &mut Rng) {
    let _ = speak(node);
    let written = mathml::write(node, r.below(2) == 0);
    // what the library writes, it reads
    let back = mathml::parse(&written);
    assert!(back.is_ok(), "the MathML written cannot be read: {written:?}: {:?}", back.err().map(|e| e.to_string()));
    let mut m = Metrics::default();
    for size in [16.0, *r.pick(&[0.0f32, -1.0, 1e-6, 1e6, 1e30, f32::NAN, f32::INFINITY])] {
        let l = layout(node, &fx.fonts, fx.font, size, r.below(2) == 0, &mut m);
        if size == 16.0 {
            assert!(l.width.is_finite() && l.ascent.is_finite() && l.descent.is_finite(), "layout size {} {} {} of {written:?}", l.width, l.ascent, l.descent);
        }
    }
}

#[test]
fn fuzz_tex() {
    let fx = fixture();
    let fx = std::panic::AssertUnwindSafe(&fx);
    fuzz(0..12000, |seed| {
        let mut r = Rng::new(seed);
        let src = tex_src(&mut r, 10);
        match tex::parse(&src) {
            Ok(node) => use_tree(&fx, &node, &mut r),
            Err(e) => {
                assert!(e.at <= src.len(), "{src:?}: error at {} past the end", e.at);
                let _ = e.to_string();
            }
        }
    });
}

#[test]
fn fuzz_mathml() {
    let fx = fixture();
    let fx = std::panic::AssertUnwindSafe(&fx);
    fuzz(0..12000, |seed| {
        let mut r = Rng::new(seed);
        let src = ml_src(&mut r, 12);
        match mathml::parse(&src) {
            Ok(node) => use_tree(&fx, &node, &mut r),
            Err(e) => {
                assert!(e.at <= src.len(), "{src:?}: error at {} past the end", e.at);
                let _ = e.to_string();
            }
        }
    });
}

/// Well-formed MathML made at random (the fuzz above mostly gives parse
/// errors): elements with random children and nasty attributes.
fn ml_tree(r: &mut Rng, depth: usize, out: &mut String) {
    let leaf = depth == 0 || r.below(3) == 0;
    if leaf {
        let (tag, text) = *r.pick(&[("mi", "x"), ("mn", "12"), ("mo", "+"), ("mo", "("), ("mo", "\u{2211}"), ("mo", "\u{222B}"), ("mtext", "a b"), ("mi", ""), ("mo", "\u{221A}"), ("mo", "|"), ("mo", "\u{2192}"), ("mn", "é")]);
        let attr = *r.pick(&["", "", " stretchy=\"true\"", " largeop=\"true\"", " mathvariant=\"double-struck\"", " minsize=\"1e30em\"", " maxsize=\"0\"", " lspace=\"-1e9em\"", " mathsize=\"0\"", " mathsize=\"1e30px\"", " form=\"prefix\""]);
        out.push_str(&format!("<{tag}{attr}>{text}</{tag}>"));
        return;
    }
    let (tag, min, max) = *r.pick(&[
        ("mrow", 0, 4),
        ("mfrac", 2, 2),
        ("msup", 2, 2),
        ("msub", 2, 2),
        ("msubsup", 3, 3),
        ("msqrt", 0, 3),
        ("mroot", 2, 2),
        ("munder", 2, 2),
        ("mover", 2, 2),
        ("munderover", 3, 3),
        ("mstyle", 0, 2),
        ("mpadded", 0, 2),
        ("menclose", 0, 2),
        ("mphantom", 1, 1),
        ("mmultiscripts", 1, 5),
        ("mtable", 0, 0),
        ("mfrac", 0, 5),
        ("msup", 1, 1),
    ]);
    let attr = match tag {
        "mstyle" => *r.pick(&["", " displaystyle=\"true\"", " scriptlevel=\"+50\"", " scriptlevel=\"-50\"", " mathsize=\"0\"", " mathsize=\"-3em\"", " mathsize=\"1e30px\""]),
        "mpadded" => *r.pick(&["", " width=\"-1e30em\"", " height=\"0\" depth=\"-5em\"", " width=\"+1e30%\"", " voffset=\"1e30em\""]),
        "menclose" => *r.pick(&["", " notation=\"box\"", " notation=\"circle updiagonalstrike x radical longdiv\"", " notation=\"\""]),
        "mfrac" => *r.pick(&["", " linethickness=\"0\"", " linethickness=\"1e30em\"", " linethickness=\"-1em\"", " bevelled=\"true\""]),
        "mtable" => *r.pick(&["", " columnalign=\"left\"", " rowspacing=\"-1e30em\" columnspacing=\"1e30em\"", " frame=\"solid\" rowlines=\"dashed none\" columnlines=\"solid\""]),
        _ => "",
    };
    out.push_str(&format!("<{tag}{attr}>"));
    if tag == "mtable" {
        for _ in 0..r.below(4) {
            out.push_str("<mtr>");
            for _ in 0..r.below(4) {
                out.push_str(r.pick(&["<mtd>", "<mtd columnspan=\"3\">", "<mtd rowspan=\"3\">", "<mtd columnspan=\"0\" rowspan=\"65536\">"]));
                ml_tree(r, depth - 1, out);
                out.push_str("</mtd>");
            }
            out.push_str("</mtr>");
        }
    } else {
        for i in 0..min + r.below(max - min + 1) {
            if tag == "mmultiscripts" && i > 0 && r.below(4) == 0 {
                out.push_str(r.pick(&["<mprescripts/>", "<none/>"]));
            } else {
                ml_tree(r, depth - 1, out);
            }
        }
    }
    out.push_str(&format!("</{tag}>"));
}

#[test]
fn fuzz_mathml_trees() {
    let fx = fixture();
    let fx = std::panic::AssertUnwindSafe(&fx);
    fuzz(0..6000, |seed| {
        let mut r = Rng::new(seed);
        let mut src = String::new();
        ml_tree(&mut r, 5, &mut src);
        if let Ok(node) = mathml::parse(&src) {
            let _ = speak(&node);
            let _ = mathml::write(&node, false);
            let mut m = Metrics::default();
            for size in [16.0, *r.pick(&[0.0f32, -1.0, 1e-6, 1e6, 1e30, f32::NAN, f32::INFINITY])] {
                let _ = layout(&node, &fx.fonts, fx.font, size, r.below(2) == 0, &mut m);
            }
        }
    });
}

/// Run `f` on a thread with the stack of a main thread (8 MB).
fn on_main_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join().unwrap();
}

/// Braces nested 90 deep and fractions nested 60 deep (inside the limit,
/// `tex::MAX_DEPTH`) parse and lay out, in a child process. 500 levels are
/// a parse error.
#[test]
fn nesting_500() {
    let (ok, how) = child("child_nesting_500");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of nesting_500"]
fn child_nesting_500() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        let fx = fixture();
        let src = format!("{}x{}", "{".repeat(90), "}".repeat(90));
        let node = tex::parse(&src).unwrap();
        let _ = layout(&node, &fx.fonts, fx.font, 16.0, true, &mut Metrics::default());
        let src = format!("{}x{}", "{".repeat(500), "}".repeat(500));
        assert!(tex::parse(&src).is_err_and(|e| e.message.contains("nested too deep")));
        let src = format!("{}x{}", "\\frac{1}{".repeat(60), "}".repeat(60));
        let node = tex::parse(&src).unwrap();
        let _ = layout(&node, &fx.fonts, fx.font, 16.0, true, &mut Metrics::default());
        let _ = speak(&node);
        let _ = mathml::write(&node, true);
    });
}

/// Bug candidate: the TeX parser is recursive with no depth limit. A
/// formula of many `{` (in a Markdown document: `$...$`) overflows the
/// stack and the process aborts.
#[test]
#[ignore = "bug: deeply nested TeX braces overflow the stack"]
fn tex_nested_braces_overflow_the_stack() {
    let (ok, how) = child("child_tex_nested_braces");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of tex_nested_braces_overflow_the_stack"]
fn child_tex_nested_braces() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for n in [500usize, 2_000, 5_000, 20_000, 200_000] {
            eprintln!("{n} levels of braces");
            let src = format!("{}x{}", "{".repeat(n), "}".repeat(n));
            let _ = tex::parse(&src);
        }
    });
}

/// The same for a chain of fractions: `\frac{1}{\frac{1}{...}}`.
#[test]
#[ignore = "bug: deeply nested TeX braces overflow the stack"]
fn tex_nested_fractions_overflow_the_stack() {
    let (ok, how) = child("child_tex_nested_fractions");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of tex_nested_fractions_overflow_the_stack"]
fn child_tex_nested_fractions() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for n in [500usize, 2_000, 5_000, 20_000, 200_000] {
            eprintln!("{n} levels of fractions");
            let src = format!("{}x{}", "\\frac{1}{".repeat(n), "}".repeat(n));
            let _ = tex::parse(&src);
        }
    });
}

#[test]
#[ignore = "bug: deeply nested MathML overflows the stack"]
fn mathml_nested_elements_overflow_the_stack() {
    let (ok, how) = child("child_mathml_nested_elements");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of mathml_nested_elements_overflow_the_stack"]
fn child_mathml_nested_elements() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for n in [500usize, 2_000, 5_000, 20_000, 200_000] {
            eprintln!("{n} levels of msqrt");
            let src = format!("{}<mi>x</mi>{}", "<msqrt>".repeat(n), "</msqrt>".repeat(n));
            let _ = mathml::parse(&src);
        }
    });
}

/// A tree that the parser takes (2000 levels) laid out, spoken and
/// written: these walk the tree with recursion too.
#[test]
#[ignore = "bug: a deep formula tree overflows the stack in layout"]
fn deep_tree_layout_overflows_the_stack() {
    let (ok, how) = child("child_deep_tree_layout");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of deep_tree_layout_overflows_the_stack"]
fn child_deep_tree_layout() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        let fx = fixture();
        for n in [500usize, 1_000, 2_000, 4_000] {
            let src = format!("{}x{}", "\\sqrt{".repeat(n), "}".repeat(n));
            eprintln!("{n} levels of roots: parse");
            let Ok(node) = tex::parse(&src) else { return };
            eprintln!("{n} levels of roots: layout");
            let _ = layout(&node, &fx.fonts, fx.font, 16.0, true, &mut Metrics::default());
            eprintln!("{n} levels of roots: speak and write");
            let _ = speak(&node);
            let _ = mathml::write(&node, true);
        }
    });
}

/// Run the test `name` of this test program in a child process with
/// `BH_CHILD` set. A stack overflow ends the child, not this run. Returns
/// how the child ended and the last lines it wrote.
fn child(name: &str) -> (bool, String) {
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", name, "--include-ignored", "--nocapture", "--test-threads=1"]).env("BH_CHILD", "1").output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect();
    (out.status.success(), format!("{:?}: {}", out.status, tail.into_iter().rev().collect::<Vec<_>>().join(" | ")))
}

fn is_child() -> bool {
    std::env::var_os("BH_CHILD").is_some()
}
