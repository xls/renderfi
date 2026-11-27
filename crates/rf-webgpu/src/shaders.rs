//! The WGSL shaders (`shaders/wgsl`), which are part of the program.
//!
//! WGSL has no preprocessor. The fragment shader has lines that only the
//! variant for transforms needs; they sit between the comment lines
//! `// #ifdef TRANSFORMS` and `// #endif`, and [`variant`] takes them out
//! for the plain shader.

/// `shaders/wgsl/ui.vert.wgsl`.
pub const UI_VERTEX: &str = include_str!("../../../shaders/wgsl/ui.vert.wgsl");
/// `shaders/wgsl/ui.frag.wgsl`, with the lines of every variant.
pub const UI_FRAGMENT: &str = include_str!("../../../shaders/wgsl/ui.frag.wgsl");

/// The source of one variant of a shader: with `transforms` the whole
/// source, without it the source less the lines for transforms. Comment
/// lines are left out too (the browser has no use for them).
pub fn variant(source: &str, transforms: bool) -> String {
    let mut out = String::with_capacity(source.len());
    let mut skip = false;
    for line in source.lines() {
        match line.trim() {
            "// #ifdef TRANSFORMS" => skip = !transforms,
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
        let plain = variant(UI_FRAGMENT, false);
        let full = variant(UI_FRAGMENT, true);
        assert!(!plain.contains("fn transformed(") && !plain.contains("clips"));
        assert!(full.contains("fn transformed(") && full.contains("var<storage, read> clips"));
        // both have the entry point and the shared functions
        for source in [&plain, &full] {
            assert!(source.contains("@fragment\nfn main("));
            assert!(source.contains("fn round_coverage("));
            assert!(!source.contains("//"), "comments are left out");
        }
        assert!(full.len() > plain.len());
    }

    #[test]
    fn braces_and_brackets_match() {
        // a cheap check that works without a WGSL compiler: every variant
        // is balanced (a cut in the wrong place would break this)
        for source in [variant(UI_VERTEX, false), variant(UI_FRAGMENT, false), variant(UI_FRAGMENT, true)] {
            for (open, close) in [('{', '}'), ('(', ')'), ('[', ']')] {
                let (a, b) = (source.matches(open).count(), source.matches(close).count());
                assert_eq!(a, b, "{open} and {close} do not match");
            }
            assert!(source.contains("fn main("));
        }
    }
}
