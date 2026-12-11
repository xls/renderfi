//! The default look (`src/widgets/widgets.css`) goes into the program
//! without its comments: about a fifth of the file. Each line stays at
//! its line, and each rule at its column, so the inspector's places
//! (`widgets.css:24`) stay right:
//!
//! - a comment with code after it on its last line becomes spaces of the
//!   same length (its line breaks stay);
//! - any other comment becomes only its line breaks;
//! - spaces at the end of a line go.
//!
//! The text inside quotes is kept as it is.

use std::env;
use std::fs;
use std::path::Path;

fn main() {
    let source = "src/widgets/widgets.css";
    println!("cargo:rerun-if-changed={source}");
    let css = fs::read_to_string(source).expect("src/widgets/widgets.css");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("widgets.css");
    fs::write(out, without_comments(&css)).expect("write widgets.css");
}

/// `css` without its comments (see the top of this file).
fn without_comments(css: &str) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == b'\\' && i + 1 < bytes.len() {
                    out.push_str(&css[i..i + 2]);
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
            }
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'/' && bytes.get(i + 1) == Some(&b'*') => {
                let end = css[i + 2..].find("*/").map_or(css.len(), |e| i + 2 + e + 2);
                let comment = &css[i..end];
                let line_end = css[end..].find('\n').map_or(css.len(), |e| end + e);
                if css[end..line_end].trim().is_empty() {
                    out.extend(comment.chars().filter(|&c| c == '\n'));
                } else {
                    out.extend(comment.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
                }
                i = end;
                continue;
            }
            None => {}
        }
        let next = css[i..].chars().next().expect("a char");
        out.push(next);
        i += next.len_utf8();
    }
    // no spaces at the end of a line
    let mut lines: Vec<&str> = out.split('\n').map(str::trim_end).collect();
    if lines.last() == Some(&"") && !css.ends_with('\n') {
        lines.pop();
    }
    lines.join("\n")
}
