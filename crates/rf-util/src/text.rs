//! Checks on text from outside, shared by the parsers.

/// How deep brackets can be inside each other in a CSS value, a
/// condition or a selector. The parsers call themselves once per level,
/// so text from outside must not choose the depth: deeper text is
/// refused before a parser reads it. Real style sheets stay far below
/// this.
pub const MAX_NESTING: usize = 32;

/// A CSS `font-stretch` (or `font-width`) value as a percentage: a
/// keyword (`condensed` is 75, `normal` 100, `expanded` 125) or a
/// percentage of 0 or more (`87.5%`). `None`: not such a value.
pub fn font_stretch(value: &str) -> Option<f32> {
    let v = value.trim().to_ascii_lowercase();
    Some(match v.as_str() {
        "ultra-condensed" => 50.0,
        "extra-condensed" => 62.5,
        "condensed" => 75.0,
        "semi-condensed" => 87.5,
        "normal" => 100.0,
        "semi-expanded" => 112.5,
        "expanded" => 125.0,
        "extra-expanded" => 150.0,
        "ultra-expanded" => 200.0,
        _ => v.strip_suffix('%')?.trim().parse::<f32>().ok().filter(|p| p.is_finite() && *p >= 0.0)?,
    })
}

/// Are the brackets `()`, `[]` and `{}` of `text` nested more than `max`
/// deep? Brackets inside quoted strings and after a backslash do not
/// count. Brackets that do not match are not an error here.
pub fn nested_deeper_than(text: &str, max: usize) -> bool {
    let (mut depth, mut quote, mut escaped) = (0usize, 0u8, false);
    for &b in text.as_bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'"' | b'\'' if quote == 0 => quote = b,
            _ if quote != 0 => {
                if b == quote {
                    quote = 0;
                }
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > max {
                    return true;
                }
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_stretch_keywords_and_percentages() {
        assert_eq!(font_stretch("condensed"), Some(75.0));
        assert_eq!(font_stretch(" Ultra-Expanded "), Some(200.0));
        assert_eq!(font_stretch("87.5%"), Some(87.5));
        assert_eq!(font_stretch("0%"), Some(0.0));
        assert_eq!(font_stretch("-5%"), None);
        assert_eq!(font_stretch("NaN%"), None);
        assert_eq!(font_stretch("75"), None);
        assert_eq!(font_stretch("wide"), None);
    }

    #[test]
    fn nesting_is_counted_outside_strings() {
        assert!(!nested_deeper_than("calc((1px + 2px) * 3)", 2));
        assert!(nested_deeper_than("calc((1px + 2px) * 3)", 1));
        assert!(!nested_deeper_than("a(b) c(d) e[f]", 1));
        assert!(!nested_deeper_than(r#""((((((" '[[[[' "#, 0));
        assert!(!nested_deeper_than(r"\(\(\(", 0));
        assert!(nested_deeper_than(&"(".repeat(33), MAX_NESTING));
        assert!(!nested_deeper_than(&"(".repeat(32), MAX_NESTING));
        assert!(!nested_deeper_than("))))((", 2));
    }
}
