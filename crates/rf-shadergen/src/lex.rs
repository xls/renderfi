//! Tokens of the GLSL source. Comments and preprocessor lines are tokens
//! too: the parser keeps comments and turns `#ifdef` into blocks.

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    /// A number as written (`0.5`, `1e-6`, `0x100u`): the text goes into
    /// every language unchanged.
    Number(String),
    Punct(&'static str),
    /// A `//` comment: the text after the two slashes.
    Comment(String),
    /// A preprocessor line without the `#`, trimmed (`ifdef EFFECTS`).
    Directive(String),
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub line: usize,
    /// The first token of its line.
    pub own_line: bool,
    /// There is an empty line between this token and the one before.
    pub blank_before: bool,
}

/// Longest first, so `<<=` wins over `<<` and `<`.
const PUNCTS: &[&str] = &[
    "<<=", ">>=", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "&=", "|=", "^=", "%=", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|", "^", "~", "?", ":", ";", ",", ".", "(", ")", "{", "}", "[", "]",
];

pub fn lex(source: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut last_line = 0;
    for (index, text) in source.lines().enumerate() {
        let line = index + 1;
        let mut rest = text;
        let mut first = true;
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            let blank_before = first && !tokens.is_empty() && line > last_line + 1;
            let own_line = first;
            first = false;
            last_line = line;
            let push = |tok: Tok, tokens: &mut Vec<Token>| tokens.push(Token { tok, line, own_line, blank_before });
            if let Some(comment) = rest.strip_prefix("//") {
                push(Tok::Comment(comment.trim_end().to_string()), &mut tokens);
                break;
            }
            if rest.starts_with("/*") {
                return Err(format!("line {line}: block comments are not supported, use //"));
            }
            if let Some(directive) = rest.strip_prefix('#') {
                if !own_line {
                    return Err(format!("line {line}: a preprocessor line must start the line"));
                }
                if directive.contains("//") {
                    return Err(format!("line {line}: no comments on preprocessor lines"));
                }
                push(Tok::Directive(directive.trim().to_string()), &mut tokens);
                break;
            }
            let c = rest.chars().next().unwrap_or(' ');
            if c.is_ascii_alphabetic() || c == '_' {
                let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
                push(Tok::Ident(rest[..end].to_string()), &mut tokens);
                rest = &rest[end..];
            } else if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
                let end = number_end(rest);
                push(Tok::Number(rest[..end].to_string()), &mut tokens);
                rest = &rest[end..];
            } else if let Some(p) = PUNCTS.iter().find(|p| rest.starts_with(**p)) {
                push(Tok::Punct(p), &mut tokens);
                rest = &rest[p.len()..];
            } else {
                return Err(format!("line {line}: unexpected character {c:?}"));
            }
        }
    }
    Ok(tokens)
}

/// The length of the number at the start of `text`.
fn number_end(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut i = 0;
    if text.starts_with("0x") || text.starts_with("0X") {
        i = 2;
        while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
            i += 1;
        }
    } else {
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            i += 1;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
    }
    if i < bytes.len() && matches!(bytes[i], b'u' | b'U' | b'f' | b'F') {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_operators() {
        let tokens = lex("x <<= 0x100u + 1e-6 * .5; // done").unwrap();
        let toks: Vec<Tok> = tokens.into_iter().map(|t| t.tok).collect();
        assert_eq!(
            toks,
            vec![
                Tok::Ident("x".into()),
                Tok::Punct("<<="),
                Tok::Number("0x100u".into()),
                Tok::Punct("+"),
                Tok::Number("1e-6".into()),
                Tok::Punct("*"),
                Tok::Number(".5".into()),
                Tok::Punct(";"),
                Tok::Comment(" done".into()),
            ]
        );
    }
}
