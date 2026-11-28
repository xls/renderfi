//! Checks on text from outside, shared by the parsers.

/// How deep brackets can be inside each other in a CSS value, a
/// condition or a selector. The parsers call themselves once per level,
/// so text from outside must not choose the depth: deeper text is
/// refused before a parser reads it. Real style sheets stay far below
/// this.
pub const MAX_NESTING: usize = 32;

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
