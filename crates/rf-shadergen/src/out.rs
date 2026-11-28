//! Text output with indentation and comments.

use crate::ast::BLANK;

#[derive(Default)]
pub struct Out {
    pub text: String,
    pub indent: usize,
}

impl Out {
    /// A line at the current indentation.
    pub fn line(&mut self, s: &str) {
        for _ in 0..self.indent {
            self.text.push_str("    ");
        }
        self.text.push_str(s);
        self.text.push('\n');
    }

    /// A line at the start of the line (preprocessor lines).
    pub fn raw(&mut self, s: &str) {
        self.text.push_str(s);
        self.text.push('\n');
    }

    /// An empty line, unless the text is empty or ends with one, or the
    /// last line opens a block.
    pub fn blank(&mut self) {
        if self.text.is_empty() || self.text.ends_with("\n\n") || self.text.ends_with("{\n") {
            return;
        }
        self.text.push('\n');
    }

    /// Comment lines (and the empty lines between them).
    pub fn comments(&mut self, lead: &[String]) {
        for line in lead {
            if line == BLANK {
                self.blank();
            } else {
                self.line(&format!("//{line}"));
            }
        }
    }

    /// Adds ` //comment` to the last line.
    pub fn trail(&mut self, comment: &Option<String>) {
        if let Some(c) = comment {
            if self.text.ends_with('\n') {
                self.text.pop();
            }
            self.text.push_str(&format!(" //{c}\n"));
        }
    }

    /// True when the text after `from` has a line of code (not only
    /// comments, empty lines and `#ifdef` lines).
    pub fn has_code_after(&self, from: usize) -> bool {
        self.text[from..].lines().any(|l| {
            let t = l.trim();
            let code = !t.is_empty() && !t.starts_with("//") && (!t.starts_with('#') || t.starts_with("#define"));
            code || t == crate::emit::KEEP.trim()
        })
    }
}
