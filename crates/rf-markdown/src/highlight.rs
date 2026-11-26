//! Syntax highlighting hooks for code blocks.

use std::ops::Range;

/// Colors code blocks: it returns classes for byte ranges of the code.
/// The view puts each range in a span with the class `tok-<class>`, so
/// CSS gives the colors (`md-span.tok-kw { color: ... }`).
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

/// A small highlighter for common languages: comments (`com`), strings
/// (`str`), numbers (`num`), keywords (`kw`) and type names (`ty`, a
/// capital first letter). Unknown languages get C-like rules; code
/// without a language gets none.
pub struct Simple;

struct Lang {
    line_comment: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    keywords: &'static [&'static str],
    types: bool,
}

const RUST_KW: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
    "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];
const C_KW: &[&str] = &[
    "auto", "bool", "break", "case", "char", "class", "const", "continue", "default", "delete", "do", "double", "else", "enum", "extern", "false", "float", "for", "if",
    "include", "inline", "int", "long", "namespace", "new", "nullptr", "private", "public", "return", "short", "signed", "sizeof", "static", "struct", "switch", "template",
    "this", "true", "typedef", "typename", "union", "unsigned", "using", "virtual", "void", "volatile", "while",
];
const JS_KW: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "delete", "do", "else", "export", "extends", "false", "finally", "for", "from",
    "function", "if", "import", "in", "instanceof", "interface", "let", "new", "null", "of", "return", "switch", "this", "throw", "true", "try", "type", "typeof",
    "undefined", "var", "void", "while", "yield",
];
const PY_KW: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "False", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
];
const SH_KW: &[&str] = &["case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in", "local", "return", "then", "while"];
const TOML_KW: &[&str] = &["true", "false"];

fn lang(name: &str) -> Option<Lang> {
    let c = |keywords| Lang { line_comment: &["//"], block_comment: Some(("/*", "*/")), keywords, types: true };
    Some(match name.to_ascii_lowercase().as_str() {
        "" | "text" | "txt" | "plain" | "markdown" | "md" => return None,
        "rust" | "rs" => c(RUST_KW),
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "glsl" | "hlsl" | "wgsl" => c(C_KW),
        "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" | "json" => c(JS_KW),
        "python" | "py" => Lang { line_comment: &["#"], block_comment: None, keywords: PY_KW, types: true },
        "sh" | "bash" | "shell" | "zsh" | "console" => Lang { line_comment: &["#"], block_comment: None, keywords: SH_KW, types: false },
        "toml" | "ini" | "yaml" | "yml" => Lang { line_comment: &["#"], block_comment: None, keywords: TOML_KW, types: false },
        "css" => Lang { line_comment: &[], block_comment: Some(("/*", "*/")), keywords: &[], types: false },
        _ => c(&[]),
    })
}

impl Highlighter for Simple {
    fn highlight(&self, name: &str, code: &str, out: &mut Vec<(Range<usize>, &'static str)>) {
        let Some(l) = lang(name) else { return };
        let b = code.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let rest = &code[i..];
            if l.line_comment.iter().any(|p| rest.starts_with(p)) {
                let end = rest.find('\n').map_or(b.len(), |e| i + e);
                out.push((i..end, "com"));
                i = end;
            } else if let Some((open, close)) = l.block_comment.filter(|(o, _)| rest.starts_with(o)) {
                let end = rest[open.len()..].find(close).map_or(b.len(), |e| i + open.len() + e + close.len());
                out.push((i..end, "com"));
                i = end;
            } else if b[i] == b'"' || b[i] == b'\'' || b[i] == b'`' {
                // a quote in Rust can be a lifetime: a string only if it closes on the line
                let q = b[i];
                let mut j = i + 1;
                while j < b.len() && b[j] != q && b[j] != b'\n' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                if j < b.len() && b[j] == q {
                    out.push((i..j + 1, "str"));
                    i = j + 1;
                } else {
                    i += 1;
                }
            } else if b[i].is_ascii_digit() && (i == 0 || !is_word(b[i - 1])) {
                let end = i + rest.bytes().take_while(|&c| c.is_ascii_alphanumeric() || c == b'.' || c == b'_').count();
                out.push((i..end, "num"));
                i = end;
            } else if is_word(b[i]) && (i == 0 || !is_word(b[i - 1])) {
                let end = i + rest.bytes().take_while(|&c| is_word(c)).count();
                let word = &code[i..end];
                if l.keywords.contains(&word) {
                    out.push((i..end, "kw"));
                } else if l.types && word.as_bytes()[0].is_ascii_uppercase() && word.len() > 1 {
                    out.push((i..end, "ty"));
                }
                i = end;
            } else {
                i += rest.chars().next().map_or(1, char::len_utf8);
            }
        }
    }
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_tokens() {
        let code = "fn main() { let s = \"hi\"; // done\n let n: Vec<u8> = 42; }";
        let mut out = Vec::new();
        Simple.highlight("rust", code, &mut out);
        let got: Vec<(&str, &str)> = out.iter().map(|(r, c)| (&code[r.clone()], *c)).collect();
        assert_eq!(got, vec![("fn", "kw"), ("let", "kw"), ("\"hi\"", "str"), ("// done", "com"), ("let", "kw"), ("Vec", "ty"), ("42", "num")]);
        out.clear();
        Simple.highlight("", code, &mut out);
        assert!(out.is_empty(), "no language: no colors");
    }
}
