//! Syntax highlighting hooks for code blocks.

use std::ops::Range;

/// Colors code blocks: it returns classes for byte ranges of the code.
/// The view puts each range in a span with the class `tok-<class>`, so
/// CSS gives the colors (`md-span.tok-keyword { color: ... }`).
pub trait Highlighter: Send + Sync {
    /// Ranges of `code` in language `lang` (the fence's first word, may be
    /// empty), in order and not overlapping, with a class name each.
    fn highlight(&self, lang: &str, code: &str, out: &mut Vec<(Range<usize>, &'static str)>);
}

/// No colors.
pub struct Plain;

impl Highlighter for Plain {
    fn highlight(&self, _lang: &str, _code: &str, _out: &mut Vec<(Range<usize>, &'static str)>) {}
}

/// The highlighter of the code editor (`rf-syntax`): the grammar of the
/// fence's language (by name or file extension: `rust`, `rs`, `glsl`,
/// `tsx`, ...). Classes are the token kinds (`keyword`, `string`,
/// `comment`, ...), colored by the `--rf-code-*` theme variables. Code
/// without a known language gets no colors.
pub struct Simple;

impl Highlighter for Simple {
    fn highlight(&self, lang: &str, code: &str, out: &mut Vec<(Range<usize>, &'static str)>) {
        if let Some(g) = rf_syntax::grammar(lang) {
            out.extend(g.highlight(code).into_iter().map(|(r, k)| (r, k.name())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_tokens() {
        let code = "fn main() { let s = \"hi\"; // done\n let n: Vec<u8> = 42; }";
        let mut out = Vec::new();
        Simple.highlight("rust", code, &mut out);
        let got: Vec<(&str, &str)> = out.iter().map(|(r, c)| (&code[r.clone()], *c)).filter(|(_, c)| *c != "punctuation" && *c != "operator").collect();
        assert_eq!(got, vec![("fn", "keyword"), ("main", "function"), ("let", "keyword"), ("\"hi\"", "string"), ("// done", "comment"), ("let", "keyword"), ("Vec", "type"), ("u8", "type"), ("42", "number")]);
        out.clear();
        Simple.highlight("", code, &mut out);
        assert!(out.is_empty(), "no language: no colors");
    }

    #[test]
    fn the_style_colors_every_token_kind() {
        // markdown.css holds the rules rf-syntax makes; this keeps them equal
        let rules = rf_syntax::theme::token_rules("md-span.tok-", &rf_syntax::theme::DARK);
        assert!(crate::STYLE.contains(&rules), "update markdown.css with:\n{rules}");
    }
}
