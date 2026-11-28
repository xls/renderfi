//! The WGSL shaders (`shaders/wgsl`), which are part of the program. They
//! are made from the GLSL UI shaders by rf-shadergen (`cargo run -p
//! rf-shadergen`): do not edit them.
//!
//! WGSL has no preprocessor. The fragment shader has lines that only some
//! variants need; they sit between the comment lines `// #ifdef TRANSFORMS`
//! (or `// #ifdef EFFECTS`) and `// #endif`, and [`variant`] cuts them out
//! for the variants that do not need them.

/// `shaders/wgsl/ui.vert.wgsl`.
pub const UI_VERTEX: &str = include_str!("../../../shaders/wgsl/ui.vert.wgsl");
/// `shaders/wgsl/ui.frag.wgsl`, with the lines of every variant.
pub const UI_FRAGMENT: &str = include_str!("../../../shaders/wgsl/ui.frag.wgsl");

/// A variant of the UI fragment shader (the defines of the GLSL one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Nearly every batch.
    Plain = 0,
    /// Batches with an instance inside a transform.
    Transforms,
    /// Batches of effect instances (layers, filters, styled boxes). It has
    /// the lines for transforms too.
    Effects,
}

/// The source of one variant of a shader: the lines of the parts it needs.
/// Comment lines are left out too (the browser has no use for them).
pub fn variant(source: &str, variant: Variant) -> String {
    let mut out = String::with_capacity(source.len());
    let mut skip = false;
    for line in source.lines() {
        match line.trim() {
            "// #ifdef TRANSFORMS" => skip = variant == Variant::Plain,
            "// #ifdef EFFECTS" => skip = variant != Variant::Effects,
            "// #endif" => skip = false,
            text if skip || text.starts_with("//") || text.is_empty() => {}
            _ => {
                // a comment at the end of a line of code goes too
                let code = line.split(" // ").next().unwrap_or(line).trim_end();
                out.push_str(code);
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plain_variant_has_no_transform_code() {
        let plain = variant(UI_FRAGMENT, Variant::Plain);
        let full = variant(UI_FRAGMENT, Variant::Transforms);
        let effects = variant(UI_FRAGMENT, Variant::Effects);
        assert!(!plain.contains("fn transformed(") && !plain.contains("clips"));
        assert!(full.contains("fn transformed(") && full.contains("var<storage, read> clips"));
        assert!(!full.contains("fn effect(") && !full.contains("FLAG_"));
        assert!(effects.contains("fn effect(") && effects.contains("fn transformed(") && effects.contains("out_color = effect(p);"));
        // all have the entry point and the shared functions
        for source in [&plain, &full, &effects] {
            assert!(source.contains("@fragment\nfn main("));
            assert!(source.contains("fn round_coverage("));
            assert!(!source.contains("//"), "comments are left out");
        }
        assert!(effects.len() > full.len() && full.len() > plain.len());
    }

    #[test]
    fn braces_and_brackets_match() {
        // a cheap check that works without a WGSL compiler: every variant
        // is balanced (a cut in the wrong place would break this)
        let all = [Variant::Plain, Variant::Transforms, Variant::Effects].map(|v| variant(UI_FRAGMENT, v));
        for source in all.into_iter().chain([variant(UI_VERTEX, Variant::Plain)]) {
            for (open, close) in [('{', '}'), ('(', ')'), ('[', ']')] {
                let (a, b) = (source.matches(open).count(), source.matches(close).count());
                assert_eq!(a, b, "{open} and {close} do not match");
            }
            assert!(source.contains("fn main("));
        }
    }
}
