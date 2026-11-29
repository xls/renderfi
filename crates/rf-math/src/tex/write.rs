//! The formula tree as TeX: the linear form of a formula, for the
//! clipboard and for screen readers. [`super::parse`] reads it back.
//!
//! What TeX cannot say (the attributes of a MathML operator, a padded
//! box) is left out; the formula reads the same.

use super::{ACCENTS, ALPHABETS};
use crate::symbols::{self, Kind};
use crate::tree::{Align, Len, Node, Style, Table, Variant, notation};

/// The tree as TeX math (without dollar signs).
pub fn write(node: &Node) -> String {
    let mut w = Writer { out: String::new() };
    w.node(node);
    w.out.trim().to_string()
}

struct Writer {
    out: String,
}

/// Opening and closing fences and how TeX writes them after `\left` and
/// `\right`.
const DELIMITERS: [(&str, &str); 12] = [("(", "("), (")", ")"), ("[", "["), ("]", "]"), ("{", "\\{"), ("}", "\\}"), ("|", "|"), ("‖", "\\|"), ("⟨", "\\langle"), ("⟩", "\\rangle"), ("", "."), ("/", "/")];

/// Matrix environments by their fences.
const MATRICES: [(&str, &str, &str); 5] = [("(", ")", "pmatrix"), ("[", "]", "bmatrix"), ("{", "}", "Bmatrix"), ("|", "|", "vmatrix"), ("‖", "‖", "Vmatrix")];

impl Writer {
    /// Add text; a space keeps a command name apart from a letter after it.
    fn push(&mut self, s: &str) {
        let starts_letter = s.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        if starts_letter && self.ends_in_command() {
            self.out.push(' ');
        }
        self.out.push_str(s);
    }

    /// Does the text end in a command name like `\alpha`?
    fn ends_in_command(&self) -> bool {
        let t = self.out.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        t.len() < self.out.len() && t.ends_with('\\') && !t.ends_with("\\\\")
    }

    fn group(&mut self, node: &Node) {
        self.push("{");
        self.node(node);
        self.push("}");
    }

    /// An argument: one character as it is, else a group.
    fn arg(&mut self, node: &Node) {
        let node = single(node);
        let simple = match node {
            Node::Ident(t) | Node::Number(t) => t.chars().count() == 1 && t.chars().all(|c| c.is_ascii_alphanumeric()),
            _ => false,
        };
        if simple { self.node(node) } else { self.group(node) }
    }

    fn node(&mut self, node: &Node) {
        match node {
            Node::Row(list) => self.row(list),
            Node::Ident(t) => self.ident(t),
            Node::Number(t) => self.push(t),
            Node::Op(op) => self.op(&op.text),
            Node::Text(t) => {
                self.push("\\text{");
                for c in t.chars() {
                    match c {
                        '{' | '}' | '\\' | '%' | '$' | '#' | '&' | '_' => {
                            self.out.push('\\');
                            self.out.push(c);
                        }
                        _ => self.out.push(c),
                    }
                }
                self.push("}");
            }
            Node::Space { width, .. } => self.space(*width),
            Node::Frac { num, den, .. } => {
                self.push("\\frac");
                self.group(num);
                self.group(den);
            }
            Node::Sqrt(body) => {
                self.push("\\sqrt");
                self.group(body);
            }
            Node::Root { base, index } => {
                self.push("\\sqrt[");
                self.node(index);
                self.push("]");
                self.group(base);
            }
            Node::Scripts { base, sub, sup } => {
                self.base(base);
                if let Some(sub) = sub {
                    self.push("_");
                    self.arg(sub);
                }
                if let Some(sup) = sup {
                    match single(sup) {
                        Node::Op(op) if op.text == "′" => self.push("'"),
                        Node::Op(op) if op.text == "″" => self.push("''"),
                        _ => {
                            self.push("^");
                            self.arg(sup);
                        }
                    }
                }
            }
            Node::UnderOver { base, under, over, .. } => self.under_over(base, under.as_deref(), over.as_deref()),
            Node::Multiscripts { base, post, pre } => {
                let pairs = |w: &mut Writer, list: &[(Option<Node>, Option<Node>)]| {
                    for (sub, sup) in list {
                        if let Some(sub) = sub {
                            w.push("_");
                            w.arg(sub);
                        }
                        if let Some(sup) = sup {
                            w.push("^");
                            w.arg(sup);
                        }
                    }
                };
                if !pre.is_empty() {
                    self.push("{}");
                    pairs(self, pre);
                }
                self.base(base);
                pairs(self, post);
            }
            Node::Table(t) => self.table(t, "matrix"),
            Node::Padded { body, .. } => self.node(body),
            Node::Phantom(body) => {
                self.push("\\phantom");
                self.group(body);
            }
            Node::Style(style, body) => self.style(style, body),
            Node::Enclose(bits, body) => {
                let name = if bits & (notation::UP_STRIKE | notation::DOWN_STRIKE) == notation::UP_STRIKE | notation::DOWN_STRIKE {
                    "\\xcancel"
                } else if bits & notation::UP_STRIKE != 0 {
                    "\\cancel"
                } else if bits & notation::DOWN_STRIKE != 0 {
                    "\\bcancel"
                } else {
                    "\\boxed"
                };
                self.push(name);
                self.group(body);
            }
            Node::Error(body) => self.node(body),
        }
    }

    fn row(&mut self, list: &[Node]) {
        // a group between fences: \left( ... \right)
        if let [Node::Op(open), middle @ .., Node::Op(close)] = list
            && let (Some(l), Some(r)) = (delimiter(&open.text), delimiter(&close.text))
            && open.stretchy != Some(false)
            && close.stretchy != Some(false)
            && is_open(&open.text)
            && is_close(&close.text)
        {
            // a matrix between fences is an environment of its own
            if let [inner] = middle
                && let Node::Table(t) = single(inner)
                && let Some(env) = MATRICES.iter().find(|m| m.0 == open.text && m.1 == close.text)
            {
                return self.table(t, env.2);
            }
            self.push("\\left");
            self.push(l);
            for n in middle {
                self.node(n);
            }
            self.push("\\right");
            self.push(r);
            return;
        }
        for n in list {
            self.node(n);
        }
    }

    fn ident(&mut self, t: &str) {
        let mut chars = t.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_alphabetic() => self.push(t),
            (Some(_), None) => match symbols::name_of(t) {
                Some(name) => self.command(name),
                None => self.push(t),
            },
            _ => {
                self.push("\\mathrm{");
                self.push(t);
                self.push("}");
            }
        }
    }

    fn command(&mut self, name: &str) {
        self.push("\\");
        self.out.push_str(name);
    }

    fn op(&mut self, text: &str) {
        match text {
            "" => {}
            "−" => self.push("-"),
            "∗" => self.push("*"),
            "{" => self.push("\\{"),
            "}" => self.push("\\}"),
            "#" | "%" | "$" | "&" | "_" => {
                self.out.push('\\');
                self.out.push_str(text);
            }
            _ if text.chars().count() > 1 && text.chars().all(char::is_alphabetic) => match symbols::by_name(text) {
                Some((_, Kind::Function)) => self.command(text),
                _ => {
                    self.push("\\operatorname{");
                    self.push(text);
                    self.push("}");
                }
            },
            _ => match symbols::name_of(text) {
                Some(name) if !text.is_ascii() => self.command(name),
                _ => self.push(text),
            },
        }
    }

    fn space(&mut self, width: Len) {
        let em = width.em + width.px / 16.0;
        let named = [(3.0 / 18.0, "\\,"), (4.0 / 18.0, "\\:"), (5.0 / 18.0, "\\;"), (-3.0 / 18.0, "\\!"), (1.0, "\\quad"), (2.0, "\\qquad"), (1.0 / 3.0, "~")];
        match named.iter().find(|n| (n.0 - em).abs() < 1e-3) {
            Some((_, name)) => self.push(name),
            None if em == 0.0 => {}
            None => {
                let em = (em * 1000.0).round() / 1000.0;
                self.push(&format!("\\hspace{{{em}em}}"));
            }
        }
    }

    /// The base of scripts: one atom, or a group.
    fn base(&mut self, base: &Node) {
        let base = single(base);
        match base {
            Node::Row(list) if list.is_empty() => self.push("{}"),
            Node::Row(list) if !is_fenced(list) => self.group(base),
            Node::Number(t) if t.chars().count() > 1 => self.group(base),
            // a script on a script needs braces
            Node::Scripts { .. } | Node::UnderOver { .. } | Node::Multiscripts { .. } => self.group(base),
            _ => self.node(base),
        }
    }

    fn under_over(&mut self, base: &Node, under: Option<&Node>, over: Option<&Node>) {
        // an accent: \hat{x}, \overline{x}, \underbrace{x}
        let accent = |n: Option<&Node>| n.and_then(|n| single(n).core_op()).and_then(|op| ACCENTS.iter().find(|a| a.1 == op.text)).map(|a| a.0);
        if under.is_none()
            && let Some(name) = accent(over)
        {
            self.command(name);
            return self.group(base);
        }
        match (under, over) {
            (Some(_), None) if accent(under) == Some("underbrace") => {
                self.command("underbrace");
                return self.group(base);
            }
            (Some(u), None) if single(u).core_op().is_some_and(|op| op.text == "_") => {
                self.command("underline");
                return self.group(base);
            }
            _ => {}
        }
        // a big operator or a limit: limits as scripts
        let big = single(base).core_op().is_some_and(|op| {
            let info = crate::opdict::lookup(&op.text, crate::tree::Form::Prefix);
            info.largeop || crate::opdict::LIMIT_NAMES.contains(&op.text.as_str())
        });
        if big {
            self.node(single(base));
            if let Some(u) = under {
                self.push("_");
                self.arg(u);
            }
            if let Some(o) = over {
                self.push("^");
                self.arg(o);
            }
            return;
        }
        match (under, over) {
            (Some(u), Some(o)) => {
                self.push("\\underset");
                self.group(u);
                self.push("{\\overset");
                self.group(o);
                self.group(base);
                self.push("}");
            }
            (Some(u), None) => {
                self.push("\\underset");
                self.group(u);
                self.group(base);
            }
            (None, Some(o)) => {
                self.push("\\overset");
                self.group(o);
                self.group(base);
            }
            (None, None) => self.node(base),
        }
    }

    fn table(&mut self, t: &Table, env: &str) {
        let aligned = t.display && t.align.len() >= 2 && t.align.iter().enumerate().all(|(i, a)| *a == if i % 2 == 0 { Align::Right } else { Align::Left });
        let env = if aligned { "aligned" } else { env };
        self.push("\\begin{");
        self.push(env);
        self.push("}");
        for (r, row) in t.rows.iter().enumerate() {
            if r > 0 {
                self.push(" \\\\ ");
            }
            for (c, cell) in row.iter().enumerate() {
                if c > 0 {
                    self.push(" & ");
                }
                self.node(cell);
            }
        }
        self.push("\\end{");
        self.push(env);
        self.push("}");
    }

    fn style(&mut self, style: &Style, body: &Node) {
        // a capital Greek letter is upright in TeX already
        if style.variant == Some(Variant::Normal)
            && let Node::Ident(t) = body
            && symbols::name_of(t).and_then(symbols::by_name).is_some_and(|s| s.1 == Kind::Upright)
            && style.color.is_none()
        {
            return self.ident(t);
        }
        let mut close = 0;
        if let Some(c) = style.color {
            self.push(&format!("\\textcolor{{#{:06x}}}{{", c & 0xFF_FFFF));
            close += 1;
        }
        if let Some(v) = style.variant
            && let Some(name) = ALPHABETS.iter().find(|a| a.1 == v && a.0 != "textbf" && a.0 != "mathnormal").map(|a| a.0)
        {
            self.command(name);
            self.push("{");
            close += 1;
        }
        let switch = match (style.display, style.level) {
            (Some(true), _) => Some("\\displaystyle "),
            (_, Some((false, 1))) => Some("\\scriptstyle "),
            (_, Some((false, 2))) => Some("\\scriptscriptstyle "),
            (Some(false), _) => Some("\\textstyle "),
            _ => None,
        };
        if let Some(s) = switch {
            self.push("{");
            self.push(s);
            close += 1;
        }
        self.node(body);
        for _ in 0..close {
            self.push("}");
        }
    }
}

/// The only node of a row of one.
fn single(node: &Node) -> &Node {
    match node {
        Node::Row(list) if list.len() == 1 => single(&list[0]),
        n => n,
    }
}

fn delimiter(text: &str) -> Option<&'static str> {
    DELIMITERS.iter().find(|d| d.0 == text).map(|d| d.1)
}

fn is_open(text: &str) -> bool {
    matches!(text, "(" | "[" | "{" | "|" | "‖" | "⟨" | "")
}

fn is_close(text: &str) -> bool {
    matches!(text, ")" | "]" | "}" | "|" | "‖" | "⟩" | "")
}

/// A row that is a group between fences (written with `\left`).
fn is_fenced(list: &[Node]) -> bool {
    matches!(list, [Node::Op(a), .., Node::Op(b)] if list.len() >= 2 && is_open(&a.text) && is_close(&b.text) && a.stretchy != Some(false) && b.stretchy != Some(false) && delimiter(&a.text).is_some() && delimiter(&b.text).is_some())
}
