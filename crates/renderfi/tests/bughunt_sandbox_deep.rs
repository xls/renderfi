//! Bug hunt: documents that are not trusted and things nested very deep
//! or chained very long, inside the default limits of a document (256 KiB
//! of CSS, 1 MiB of markup). The stack must not run out: that ends the
//! process, and no guard can catch it.
//!
//! Each test runs the document on a thread with a stack of 8 MiB (the main
//! thread of a Linux or macOS program; the main thread of a Windows
//! program has 1 MiB). Run one test at a time: a stack overflow ends the
//! whole test program, so the "failure" of these tests is "stack
//! overflow, aborting" and exit code 134, not a failed assert.
//!
//! `explore` is driven by the environment, to try other cases and depths
//! without a new build:
//! `BH_CASE=not BH_DEPTH=5000 BH_STACK_KB=8192 <test program> --ignored --exact explore`

use renderfi::{DocumentPolicy, DocumentSource, Ui};

const STACK: usize = 8 << 20;

/// Load `doc` as a document that is not trusted and run two frames, on a
/// thread with `stack` bytes of stack. Returns whether it loaded.
fn run_on(stack: usize, doc: String) -> bool {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let mut ui = Ui::with_threads(1);
            let root = ui.load_markup(r#"<box id="root" style="width: 400; height: 300"><box id="frame" style="width: 200; height: 100"/></box>"#).unwrap();
            ui.set_root(root).unwrap();
            let frame = ui.find("frame").unwrap();
            let r = ui.load_document(frame, DocumentSource::Markup { text: &doc, base: None }, &DocumentPolicy::untrusted());
            ui.update(400.0, 300.0);
            ui.update(400.0, 300.0);
            if let Err(e) = &r {
                eprintln!("not loaded: {}", e.chars().take(200).collect::<String>());
            }
            r.is_ok()
        })
        .unwrap()
        .join()
        .expect("the document thread panicked")
}

fn sheet(css: String) -> String {
    assert!(css.len() <= 256 << 10, "{} bytes of CSS: over the limit of a document", css.len());
    format!("<box><style>{css}</style><box/></box>")
}

fn nest(open: &str, inner: &str, n: usize) -> String {
    format!("{}{inner}{}", open.repeat(n), ")".repeat(n))
}

/// The document of a case at depth `n`.
fn case(name: &str, n: usize) -> String {
    match name {
        // custom properties that name each other in a chain
        "var_chain" => {
            let mut css = String::from("box {");
            for i in 0..n {
                css.push_str(&format!("--v{}:var(--v{});", i, i + 1));
            }
            css.push_str(&format!("--v{n}:5px; width: var(--v0) }}"));
            sheet(css)
        }
        // selectors inside selectors
        "not" => sheet(format!("{} {{ width: 5px }}", nest(":not(", "box", n))),
        "is" => sheet(format!("{} {{ width: 5px }}", nest(":is(", "box", n))),
        "where" => sheet(format!("{} {{ width: 5px }}", nest(":where(", "box", n))),
        "has" => sheet(format!("box{} {{ width: 5px }}", nest(":has(", "box", n))),
        // values
        "calc_parens" => sheet(format!("box {{ width: calc({}) }}", nest("(", "1px", n))),
        "calc_calc" => sheet(format!("box {{ width: {} }}", nest("calc(", "1px", n))),
        "min" => sheet(format!("box {{ width: {} }}", nest("min(", "1px", n))),
        "clamp" => sheet(format!("box {{ width: {} }}", nest("clamp(1px, ", "2px, 3px", n))),
        "gradient" => sheet(format!("box {{ background-image: {} }}", nest("linear-gradient(", "red, blue", n))),
        "translate" => sheet(format!("box {{ transform: {} }}", nest("translate(", "1px", n))),
        "rgb" => sheet(format!("box {{ color: {} }}", nest("rgb(", "1 2 3", n))),
        "color_mix" => sheet(format!("box {{ color: {} }}", nest("color-mix(in srgb, ", "red, blue", n))),
        "drop_shadow" => sheet(format!("box {{ filter: {} }}", nest("drop-shadow(", "1px 1px red", n))),
        "url" => sheet(format!("box {{ background-image: {} }}", nest("url(", "a", n))),
        "var_fallback" => sheet(format!("box {{ width: {} }}", nest("var(--x,", "5px", n))),
        // the same values in a style attribute
        "attr_calc_parens" => format!("<box style=\"width: calc({})\"/>", nest("(", "1px", n)),
        "attr_calc_calc" => format!("<box style=\"width: {}\"/>", nest("calc(", "1px", n)),
        "attr_min" => format!("<box style=\"width: {}\"/>", nest("min(", "1px", n)),
        "attr_gradient" => format!("<box style=\"background-image: {}\"/>", nest("linear-gradient(", "red, blue", n)),
        "attr_translate" => format!("<box style=\"transform: {}\"/>", nest("translate(", "1px", n)),
        "attr_rgb" => format!("<box style=\"color: {}\"/>", nest("rgb(", "1 2 3", n)),
        "attr_color_mix" => format!("<box style=\"color: {}\"/>", nest("color-mix(in srgb, ", "red, blue", n)),
        "attr_drop_shadow" => format!("<box style=\"filter: {}\"/>", nest("drop-shadow(", "1px 1px red", n)),
        // an attribute that is a number or a size, not a style
        "attr_width" => format!("<box width=\"{}\"/>", nest("calc(", "1px", n)),
        // at-rules inside at-rules
        "media" => sheet(format!("{}box{{width: 5px}}{}", "@media all{".repeat(n), "}".repeat(n))),
        "container" => sheet(format!("{}box{{width: 5px}}{}", "@container (min-width: 1px){".repeat(n), "}".repeat(n))),
        "supports" => sheet(format!("{}box{{width: 5px}}{}", "@supports (width: 1px){".repeat(n), "}".repeat(n))),
        "layer" => sheet(format!("{}box{{width: 5px}}{}", "@layer a{".repeat(n), "}".repeat(n))),
        "supports_cond" => sheet(format!("@supports {} {{ box {{ width: 5px }} }}", nest("(", "width: 1px", n))),
        "supports_not" => sheet(format!("@supports {} {{ box {{ width: 5px }} }}", nest("not (", "width: 1px", n))),
        "media_cond" => sheet(format!("@media {} {{ box {{ width: 5px }} }}", nest("(", "min-width: 1px", n))),
        "container_cond" => sheet(format!("@container {} {{ box {{ width: 5px }} }}", nest("(", "min-width: 1px", n))),
        // rules inside rules
        "rule_blocks" => sheet(format!("{}width: 5px{}", "box{".repeat(n), "}".repeat(n))),
        // an svg written in the src attribute, with deep values of its own
        "svg_calc" => format!("<svg src='<svg width=\"10\" height=\"10\"><rect width=\"{}\" height=\"1\"/></svg>'/>", nest("calc(", "1px", n)),
        "svg_transform" => format!("<svg src='<svg width=\"10\" height=\"10\"><rect transform=\"{}\" width=\"1\" height=\"1\"/></svg>'/>", nest("translate(", "1", n)),
        "svg_fill" => format!("<svg src='<svg width=\"10\" height=\"10\"><rect fill=\"{}\" width=\"1\" height=\"1\"/></svg>'/>", nest("rgb(", "1,2,3", n)),
        "svg_filter" => format!("<svg src='<svg width=\"10\" height=\"10\"><rect style=\"filter:{}\" width=\"1\" height=\"1\"/></svg>'/>", nest("drop-shadow(", "1px 1px red", n)),
        "svg_var" => format!("<svg src='<svg width=\"10\" height=\"10\"><rect style=\"fill:{}\" width=\"1\" height=\"1\"/></svg>'/>", nest("var(--x,", "red", n)),
        "svg_css_not" => format!("<svg src='<svg width=\"10\" height=\"10\"><style>{} {{ fill: red }}</style><rect width=\"1\" height=\"1\"/></svg>'/>", nest(":not(", "rect", n)),
        other => panic!("no case named {other}"),
    }
}

/// Try one case: `BH_CASE`, `BH_DEPTH`, `BH_STACK_KB` (default 8192).
#[test]
#[ignore = "hunt: driven by the environment, run by hand"]
fn explore() {
    let name = std::env::var("BH_CASE").expect("set BH_CASE");
    let n: usize = std::env::var("BH_DEPTH").ok().and_then(|v| v.parse().ok()).expect("set BH_DEPTH");
    let stack = std::env::var("BH_STACK_KB").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(8192) << 10;
    let doc = case(&name, n);
    let len = doc.len();
    let loaded = run_on(stack, doc);
    eprintln!("case {name} depth {n} ({len} bytes) on {} KiB of stack: no crash (loaded: {loaded})", stack >> 10);
}

/// BUG: selectors inside `:not()` are parsed (and later matched) by
/// recursion with no depth limit. `:not(:not(:not(...` 40000 deep is
/// 240 KiB of CSS, inside the 256 KiB a document may have. The stack of
/// the UI thread runs out and the process ends. `:is()` and `:where()`
/// take the same path.
#[test]
#[ignore = "bug: deeply nested :not() in a document's CSS overflows the stack"]
fn nested_not_selectors_cannot_end_the_process() {
    run_on(STACK, case("not", 40_000));
}

#[test]
#[ignore = "bug: deeply nested :is() in a document's CSS overflows the stack"]
fn nested_is_selectors_cannot_end_the_process() {
    run_on(STACK, case("is", 40_000));
}

/// BUG: custom properties that name each other in a long chain
/// (`--v0: var(--v1); --v1: var(--v2); ...`) are resolved by recursion
/// with no depth limit: `VarResolver::resolve` -> `substitute` -> `lookup`
/// -> `resolve` (rf-markup/src/cascade.rs:726). `MAX_DEPTH` counts only
/// the nesting of fallbacks; each `resolve` starts `substitute` at depth 0
/// again. 6000 properties (100 KiB of CSS) overflow a stack of 1 MiB: the
/// main thread of a Windows program, and any helper thread with a small
/// stack. 12000 properties (the most that fit a document) pass on 8 MiB
/// in this build.
#[test]
#[ignore = "bug: a long chain of var() references overflows a 1 MiB stack"]
fn a_chain_of_custom_properties_on_a_small_stack() {
    run_on(1 << 20, case("var_chain", 6_000));
}
