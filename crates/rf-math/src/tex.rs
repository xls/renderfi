//! A TeX math subset to the formula tree.
//!
//! Handled: `^ _ '`, groups, `\frac \dfrac \tfrac \binom`, `\sqrt[n]{}`,
//! `\left \middle \right`, `\big...\Bigg`, big operators with limits
//! (`\limits`, `\nolimits`), Greek and other symbols (`symbols.rs`),
//! function names, `\operatorname`, alphabets (`\mathbf \mathit \mathrm
//! \mathbb \mathcal \mathfrak \mathsf \mathtt`), `\text`, accents
//! (`\hat \bar \vec \tilde \dot ...`, `\widehat`, `\overline`,
//! `\overbrace`, `\overrightarrow`), `\overset \underset \stackrel`,
//! `\xrightarrow`, spaces, styles, `\color`, `\phantom`, `\boxed`,
//! `\cancel`, `\not`, and the environments `matrix`, `pmatrix`, `bmatrix`,
//! `Bmatrix`, `vmatrix`, `Vmatrix`, `smallmatrix`, `cases`, `array`,
//! `aligned` (`align`, `split`) and `gathered`.
//!
//! TeX gives every atom a class and spaces them by a table. MathML spaces
//! by the operator dictionary and the place in the row. The two differ in
//! a few cases, which this parser writes into the tree: a sign after an
//! operator (`a = -b`) gets the prefix form, and function names get their
//! thin spaces.

mod write;
pub use write::write;

use crate::opdict::{self, Class};
use crate::symbols::{self, Kind};
use crate::tree::{Align, Form, Len, Node, Op, Style, Table, Variant, notation, parse_color};

/// Why a source did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset in the source.
    pub at: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at {})", self.message, self.at)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok<'a> {
    /// `\name` or `\` and one other character.
    Cmd(&'a str),
    Char(char),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    /// `\\`
    Break,
    Eof,
}

const THIN: f32 = 3.0 / 18.0;
const MEDIUM: f32 = 4.0 / 18.0;
const THICK: f32 = 5.0 / 18.0;

/// Accent commands: (name, the accent, stretches over the base).
const ACCENTS: [(&str, &str, bool); 20] = [
    ("hat", "\u{302}", false),
    ("widehat", "\u{302}", true),
    ("tilde", "\u{303}", false),
    ("widetilde", "\u{303}", true),
    ("bar", "\u{304}", false),
    ("vec", "\u{20D7}", false),
    ("dot", "\u{307}", false),
    ("ddot", "\u{308}", false),
    ("dddot", "\u{20DB}", false),
    ("acute", "\u{301}", false),
    ("grave", "\u{300}", false),
    ("breve", "\u{306}", false),
    ("check", "\u{30C}", false),
    ("mathring", "\u{30A}", false),
    ("overline", "‾", true),
    ("overrightarrow", "→", true),
    ("overleftarrow", "←", true),
    ("overleftrightarrow", "↔", true),
    ("overbrace", "⏞", true),
    ("underbrace", "⏟", true),
];

const ALPHABETS: [(&str, Variant); 13] = [
    ("mathrm", Variant::Normal),
    ("mathnormal", Variant::Italic),
    ("mathit", Variant::Italic),
    ("mathbf", Variant::Bold),
    ("boldsymbol", Variant::BoldItalic),
    ("bm", Variant::BoldItalic),
    ("mathbb", Variant::DoubleStruck),
    ("mathcal", Variant::Script),
    ("mathscr", Variant::Script),
    ("mathfrak", Variant::Fraktur),
    ("mathsf", Variant::SansSerif),
    ("mathtt", Variant::Monospace),
    ("textbf", Variant::Bold),
];

/// Space commands and their width in em.
const SPACES: [(&str, f32); 12] = [
    (",", THIN),
    ("thinspace", THIN),
    (":", MEDIUM),
    (">", MEDIUM),
    (";", THICK),
    ("!", -THIN),
    ("negthinspace", -THIN),
    (" ", 1.0 / 3.0),
    ("enspace", 0.5),
    ("quad", 1.0),
    ("qquad", 2.0),
    ("nobreakspace", 1.0 / 3.0),
];

/// `\not` and a relation as one character.
const NEGATED: [(&str, &str); 14] = [
    ("=", "≠"),
    ("∈", "∉"),
    ("≡", "≢"),
    ("<", "≮"),
    (">", "≯"),
    ("≤", "≰"),
    ("≥", "≱"),
    ("⊂", "⊄"),
    ("⊆", "⊈"),
    ("∼", "≁"),
    ("≈", "≉"),
    ("∃", "∄"),
    ("∣", "∤"),
    ("∥", "∦"),
];

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    /// How many lists and atoms are open around `pos`.
    depth: usize,
}

/// How deep a formula can be nested: groups in groups, fractions in
/// fractions. The parser, the layout and the writers call themselves once
/// per level, so a formula from outside must not choose the depth. A
/// group counts twice (the atom and its list): about 100 levels of
/// braces fit.
pub const MAX_DEPTH: usize = 200;

type Res<T> = Result<T, ParseError>;

/// A parsed atom, and whether scripts on it go above and below (`\sum`,
/// `\lim`, `\overbrace`).
struct Atom {
    node: Node,
    limits: bool,
}

impl From<Node> for Atom {
    fn from(node: Node) -> Atom {
        Atom { node, limits: false }
    }
}

/// Parse TeX math (the part between the dollar signs).
pub fn parse(src: &str) -> Result<Node, ParseError> {
    let mut p = Parser { src, pos: 0, depth: 0 };
    let list = p.list(None)?;
    match p.next() {
        Tok::Eof => Ok(Node::row(list)),
        Tok::Close => p.fail("'}' without '{'"),
        Tok::Amp | Tok::Break => p.fail("'&' and '\\\\' need an environment like \\begin{aligned}"),
        t => p.fail(format!("unexpected {t:?}")),
    }
}

impl<'a> Parser<'a> {
    fn fail<T>(&self, message: impl Into<String>) -> Res<T> {
        Err(ParseError { at: self.pos.min(self.src.len()), message: message.into() })
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    /// The next token and the position after it.
    fn scan(&self) -> (Tok<'a>, usize) {
        // white space and comments (`%` to the end of the line) first
        let mut at = self.pos;
        let rest = loop {
            let rest = self.src[at..].trim_start();
            at = self.src.len() - rest.len();
            if !rest.starts_with('%') {
                break rest;
            }
            at = rest.find('\n').map_or(self.src.len(), |n| at + n);
        };
        let mut chars = rest.chars();
        let Some(c) = chars.next() else { return (Tok::Eof, at) };
        let len = c.len_utf8();
        match c {
            '{' => (Tok::Open, at + 1),
            '}' => (Tok::Close, at + 1),
            '^' => (Tok::Sup, at + 1),
            '_' => (Tok::Sub, at + 1),
            '&' => (Tok::Amp, at + 1),
            '\\' => {
                let name = &rest[1..];
                let n = name.chars().take_while(char::is_ascii_alphabetic).count();
                match name.chars().next() {
                    None => (Tok::Cmd(""), at + 1),
                    Some('\\') => (Tok::Break, at + 2),
                    Some(o) if n == 0 => (Tok::Cmd(&name[..o.len_utf8()]), at + 1 + o.len_utf8()),
                    Some(_) => (Tok::Cmd(&name[..n]), at + 1 + n),
                }
            }
            _ => (Tok::Char(c), at + len),
        }
    }

    fn peek(&self) -> Tok<'a> {
        self.scan().0
    }

    fn next(&mut self) -> Tok<'a> {
        let (t, end) = self.scan();
        self.pos = end;
        t
    }

    /// A list of atoms up to something that ends it (not consumed).
    /// `before`: the class of what stands before the list (for spacing).
    fn list(&mut self, before: Option<Class>) -> Res<Vec<Node>> {
        self.enter()?;
        let mut list = self.raw_list()?;
        self.depth -= 1;
        fix_spacing(&mut list, before);
        Ok(list)
    }

    /// One level deeper, or an error at the limit. (After an error the
    /// parse ends, so only the good path counts back.)
    fn enter(&mut self) -> Res<()> {
        if self.depth >= MAX_DEPTH {
            return self.fail("the formula is nested too deep");
        }
        self.depth += 1;
        Ok(())
    }

    fn raw_list(&mut self) -> Res<Vec<Node>> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Tok::Eof | Tok::Close | Tok::Amp | Tok::Break | Tok::Cmd("right" | "end" | "middle") => return Ok(out),
                Tok::Cmd(c @ ("displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle")) => {
                    // a style switch: the rest of the list
                    self.next();
                    let style = match c {
                        "displaystyle" => Style { display: Some(true), level: Some((false, 0)), ..Style::default() },
                        "textstyle" => Style { display: Some(false), level: Some((false, 0)), ..Style::default() },
                        "scriptstyle" => Style { display: Some(false), level: Some((false, 1)), ..Style::default() },
                        _ => Style { display: Some(false), level: Some((false, 2)), ..Style::default() },
                    };
                    let rest = self.list(None)?;
                    out.push(Node::Style(style, Box::new(Node::row(rest))));
                    return Ok(out);
                }
                Tok::Cmd("color") => {
                    self.next();
                    let color = self.color()?;
                    let rest = self.list(None)?;
                    out.push(Node::Style(Style { color: Some(color), ..Style::default() }, Box::new(Node::row(rest))));
                    return Ok(out);
                }
                _ => {
                    let atom = self.atom(false)?;
                    out.push(self.scripts(atom)?);
                }
            }
        }
    }

    /// `^`, `_`, primes, `\limits` and `\nolimits` after an atom.
    fn scripts(&mut self, atom: Atom) -> Res<Node> {
        let Atom { mut node, mut limits } = atom;
        let (mut sub, mut sup): (Option<Node>, Option<Node>) = (None, None);
        let mut primes = 0;
        loop {
            match self.peek() {
                Tok::Sup => {
                    self.next();
                    if sup.is_some() {
                        return self.fail("two superscripts on one base (use braces)");
                    }
                    sup = Some(self.atom(true)?.node);
                }
                Tok::Sub => {
                    self.next();
                    if sub.is_some() {
                        return self.fail("two subscripts on one base (use braces)");
                    }
                    sub = Some(self.atom(true)?.node);
                }
                Tok::Char('\'') if sup.is_none() => {
                    self.next();
                    primes += 1;
                }
                Tok::Cmd(c @ ("limits" | "nolimits")) => {
                    self.next();
                    limits = c == "limits";
                    if let Some(op) = node.core_op_mut() {
                        op.movablelimits = Some(false);
                    }
                }
                _ => break,
            }
        }
        if primes > 0 {
            // primes join the base; other scripts go on the primed base
            let mark = Node::op(["′", "″", "‴", "⁗"][primes.min(4) - 1]);
            if sup.is_none() && sub.is_none() {
                return Ok(Node::superscript(node, mark));
            }
            node = Node::superscript(node, mark);
        }
        if sub.is_none() && sup.is_none() {
            return Ok(node);
        }
        let (sub, sup) = (sub.map(Box::new), sup.map(Box::new));
        Ok(if limits { Node::UnderOver { base: Box::new(node), under: sub, over: sup, accent: Some(false) } } else { Node::Scripts { base: Box::new(node), sub, sup } })
    }

    /// A required argument: a group or one token.
    fn arg(&mut self) -> Res<Node> {
        Ok(self.atom(true)?.node)
    }

    /// The text of a `{...}` argument as written (for `\text`, names, colours).
    fn raw_arg(&mut self) -> Res<&'a str> {
        if self.next() != Tok::Open {
            return self.fail("expected '{'");
        }
        let start = self.pos;
        let mut depth = 1;
        let mut escaped = false;
        for (i, c) in self.rest().char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos = start + i + 1;
                        return Ok(&self.src[start..start + i]);
                    }
                }
                _ => {}
            }
        }
        self.pos = self.src.len();
        self.fail("missing '}'")
    }

    fn color(&mut self) -> Res<u32> {
        let name = self.raw_arg()?;
        parse_color(name).ok_or(()).or_else(|_| self.fail(format!("unknown colour '{name}'")))
    }

    /// An optional `[...]` argument.
    fn optional(&mut self) -> Res<Option<Node>> {
        if self.peek() != Tok::Char('[') {
            return Ok(None);
        }
        self.next();
        // up to the ']' of this level: brackets inside braces do not count
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Tok::Char(']') => {
                    self.next();
                    fix_spacing(&mut out, None);
                    return Ok(Some(Node::row(out)));
                }
                Tok::Eof | Tok::Close => return self.fail("missing ']'"),
                _ => {
                    let atom = self.atom(false)?;
                    out.push(self.scripts(atom)?);
                }
            }
        }
    }

    /// The delimiter after `\left`, `\right`, `\big`: "" for `.`.
    fn delimiter(&mut self) -> Res<&'static str> {
        let found = match self.next() {
            Tok::Char(c) => [('(', "("), (')', ")"), ('[', "["), (']', "]"), ('|', "|"), ('/', "/"), ('.', ""), ('<', "⟨"), ('>', "⟩")].iter().find(|d| d.0 == c).map(|d| d.1),
            Tok::Cmd("{") => Some("{"),
            Tok::Cmd("}") => Some("}"),
            Tok::Cmd("|") => Some("‖"),
            Tok::Cmd(name) => symbols::by_name(name).filter(|s| s.1 == Kind::Op || name == "backslash").map(|s| s.0),
            _ => None,
        };
        found.ok_or(()).or_else(|_| self.fail("expected a delimiter like ( [ \\{ | \\langle or ."))
    }

    /// An operator that grows with what it encloses.
    fn fence(text: &str, form: Form) -> Node {
        Node::Op(Op { form: Some(form), stretchy: Some(true), symmetric: Some(true), ..Op::new(text) })
    }

    /// `body` between two growing delimiters ("" for none) in one row.
    fn fenced(open: &str, mut body: Vec<Node>, close: &str) -> Node {
        if !open.is_empty() {
            body.insert(0, Self::fence(open, Form::Prefix));
        }
        if !close.is_empty() {
            body.push(Self::fence(close, Form::Postfix));
        }
        Node::Row(body)
    }

    /// One atom. `single`: an argument, so `12` is the digit 1 only.
    fn atom(&mut self, single: bool) -> Res<Atom> {
        self.enter()?;
        let atom = self.atom_inner(single)?;
        self.depth -= 1;
        Ok(atom)
    }

    fn atom_inner(&mut self, single: bool) -> Res<Atom> {
        let start = self.pos;
        match self.next() {
            Tok::Open => {
                let list = self.list(None)?;
                if self.next() != Tok::Close {
                    self.pos = start;
                    return self.fail("missing '}'");
                }
                Ok(Node::row(list).into())
            }
            Tok::Char(c) => Ok(self.character(c, single).into()),
            Tok::Cmd(name) => self.command(name),
            Tok::Eof => self.fail("something is missing at the end"),
            Tok::Close => self.fail("'}' without '{'"),
            t => self.fail(format!("unexpected {t:?}")),
        }
    }

    fn character(&mut self, c: char, single: bool) -> Node {
        match c {
            '0'..='9' => {
                let mut text = String::from(c);
                loop {
                    let mut it = self.rest().chars();
                    match (it.next(), it.next()) {
                        _ if single => break,
                        (Some(d @ '0'..='9'), _) => text.push(d),
                        (Some('.'), Some('0'..='9')) => text.push('.'),
                        _ => break,
                    }
                    self.pos += 1;
                }
                Node::Number(text)
            }
            '-' => Node::op("−"),
            '*' => Node::op("∗"),
            '~' => Node::space(1.0 / 3.0),
            '(' | ')' | '[' | ']' | '|' | '/' | '.' => Node::Op(Op::fixed(c)),
            c if c.is_alphabetic() => Node::Ident(c.to_string()),
            _ => Node::op(c),
        }
    }

    fn command(&mut self, name: &'a str) -> Res<Atom> {
        if let Some(&(_, accent, wide)) = ACCENTS.iter().find(|a| a.0 == name) {
            let base = Box::new(self.arg()?);
            let mark = Some(Box::new(Node::Op(Op { stretchy: Some(wide), ..Op::new(accent) })));
            let brace = name.ends_with("brace");
            let node = if name == "underbrace" { Node::UnderOver { base, under: mark, over: None, accent: Some(true) } } else { Node::UnderOver { base, under: None, over: mark, accent: Some(true) } };
            return Ok(Atom { node, limits: brace });
        }
        if let Some(&(_, variant)) = ALPHABETS.iter().find(|a| a.0 == name) {
            let style = Style { variant: Some(variant), ..Style::default() };
            let body = if name == "textbf" { Node::text(self.text_arg()?) } else { self.arg()? };
            return Ok(Node::Style(style, Box::new(body)).into());
        }
        if let Some(&(_, em)) = SPACES.iter().find(|s| s.0 == name) {
            return Ok(Node::space(em).into());
        }
        if let Some((text, kind)) = symbols::by_name(name) {
            return Ok(match kind {
                Kind::Ident => Node::ident(text).into(),
                Kind::Upright => Node::Style(Style { variant: Some(Variant::Normal), ..Style::default() }, Box::new(Node::ident(text))).into(),
                Kind::Op => {
                    let info = opdict::lookup(text, Form::Prefix);
                    Atom { node: Node::op(text), limits: info.largeop && info.movablelimits }
                }
                Kind::Function => Self::function(text, opdict::LIMIT_NAMES.contains(&name)),
            });
        }
        let boxed = |n: Node| Box::new(n);
        Ok(match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => {
                let (num, den) = (boxed(self.arg()?), boxed(self.arg()?));
                let binom = name.ends_with("binom");
                let frac = Node::Frac { num, den, thickness: binom.then_some(Len::default()) };
                let frac = if binom { Self::fenced("(", vec![frac], ")") } else { frac };
                let display = match name.as_bytes()[0] {
                    b'd' | b'c' => Some(true),
                    b't' => Some(false),
                    _ => None,
                };
                Node::styled(Style { display, ..Style::default() }, frac)
            }
            "sqrt" => match self.optional()? {
                Some(index) => Node::Root { base: boxed(self.arg()?), index: boxed(index) },
                None => Node::Sqrt(boxed(self.arg()?)),
            },
            "left" => {
                let open = self.delimiter()?;
                let mut body = self.list(Some(Class::Open))?;
                while self.peek() == Tok::Cmd("middle") {
                    self.next();
                    let thin = Some(Len::em(THIN));
                    let Node::Op(bar) = Self::fence(self.delimiter()?, Form::Infix) else { unreachable!() };
                    body.push(Node::Op(Op { lspace: thin, rspace: thin, ..bar }));
                    body.extend(self.list(Some(Class::Open))?);
                }
                if self.next() != Tok::Cmd("right") {
                    return self.fail("\\left without \\right");
                }
                Self::fenced(open, body, self.delimiter()?)
            }
            "right" => return self.fail("\\right without \\left"),
            "middle" => return self.fail("\\middle outside \\left ... \\right"),
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr" | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                let size = Len::em(match name.trim_end_matches(['l', 'r', 'm']) {
                    "big" => 1.2,
                    "Big" => 1.8,
                    "bigg" => 2.4,
                    _ => 3.0,
                });
                let form = match name.as_bytes()[name.len() - 1] {
                    b'l' => Some(Form::Prefix),
                    b'r' => Some(Form::Postfix),
                    b'm' => Some(Form::Infix),
                    _ => None,
                };
                let text = self.delimiter()?;
                Node::Op(Op { form, stretchy: Some(true), symmetric: Some(true), minsize: Some(size), maxsize: Some(size), ..Op::new(text) })
            }
            "begin" => self.environment()?,
            "end" => return self.fail("\\end without \\begin"),
            "text" | "textrm" | "mbox" | "textnormal" | "textup" => Node::text(self.text_arg()?),
            "textit" => Node::Style(Style { variant: Some(Variant::Italic), ..Style::default() }, boxed(Node::text(self.text_arg()?))),
            "operatorname" => {
                let star = self.rest().starts_with('*');
                self.pos += star as usize;
                let text = self.raw_arg()?.replace("\\,", " ").replace(['\\', '{', '}'], "");
                return Ok(Self::function(text.trim(), star));
            }
            "underline" => Node::UnderOver { base: boxed(self.arg()?), under: Some(boxed(Node::op("_"))), over: None, accent: Some(true) },
            "overset" | "stackrel" | "underset" => {
                let (script, base) = (Some(boxed(self.arg()?)), boxed(self.arg()?));
                if name == "underset" { Node::UnderOver { base, under: script, over: None, accent: Some(false) } } else { Node::UnderOver { base, under: None, over: script, accent: Some(false) } }
            }
            "xrightarrow" | "xleftarrow" => {
                // the arrow grows as wide as the text on it, with some room
                let wide = |n: Node| Node::Row(vec![Node::space(0.4), n, Node::space(0.4)]);
                let under = self.optional()?.map(|n| boxed(wide(n)));
                let over = Some(boxed(wide(self.arg()?)));
                let arrow = Node::op(if name == "xrightarrow" { "→" } else { "←" });
                Node::UnderOver { base: boxed(arrow), under, over, accent: Some(false) }
            }
            "hspace" | "mspace" | "kern" | "mkern" | "hskip" => {
                let text = self.raw_arg()?;
                match Len::parse(text) {
                    Some(width) => Node::Space { width, height: Len::default(), depth: Len::default() },
                    None => return self.fail(format!("'{text}' is not a length like 1em")),
                }
            }
            "textcolor" => {
                let color = self.color()?;
                Node::Style(Style { color: Some(color), ..Style::default() }, boxed(self.arg()?))
            }
            "phantom" => Node::Phantom(boxed(self.arg()?)),
            "hphantom" => Node::Padded { body: boxed(Node::Phantom(boxed(self.arg()?))), width: None, height: Some(Len::default()), depth: Some(Len::default()), lspace: Len::default(), voffset: Len::default() },
            "vphantom" => Node::Padded { body: boxed(Node::Phantom(boxed(self.arg()?))), width: Some(Len::default()), height: None, depth: None, lspace: Len::default(), voffset: Len::default() },
            "boxed" => Node::Enclose(notation::BOX, boxed(self.arg()?)),
            "cancel" => Node::Enclose(notation::UP_STRIKE, boxed(self.arg()?)),
            "bcancel" => Node::Enclose(notation::DOWN_STRIKE, boxed(self.arg()?)),
            "xcancel" => Node::Enclose(notation::UP_STRIKE | notation::DOWN_STRIKE, boxed(self.arg()?)),
            "not" => {
                let next = self.arg()?;
                let negated = match &next {
                    Node::Op(op) => NEGATED.iter().find(|n| n.0 == op.text).map(|n| n.1),
                    _ => None,
                };
                match negated {
                    Some(text) => Node::op(text),
                    None => Node::Enclose(notation::UP_STRIKE, boxed(next)),
                }
            }
            "bmod" => Node::Op(Op { form: Some(Form::Infix), lspace: Some(Len::em(MEDIUM)), rspace: Some(Len::em(MEDIUM)), ..Op::new("mod") }),
            "pmod" => {
                let n = self.arg()?;
                Node::Row(vec![Node::space(1.0), Node::Op(Op::fixed("(")), Node::text("mod"), Node::space(1.0 / 3.0), n, Node::Op(Op::fixed(")"))])
            }
            "{" | "}" => Node::Op(Op::fixed(name)),
            "|" => Node::Op(Op::fixed("‖")),
            "%" | "$" | "#" | "&" | "_" => Node::text(name),
            "" => return self.fail("'\\' at the end"),
            _ => {
                self.pos -= name.len() + 1;
                return self.fail(format!("unknown command \\{name}"));
            }
        }
        .into())
    }

    /// A function name: upright, with thin spaces from [`fix_spacing`].
    fn function(text: &str, limits: bool) -> Atom {
        let zero = Some(Len::default());
        Atom { node: Node::Op(Op { form: Some(Form::Prefix), lspace: zero, rspace: zero, movablelimits: Some(limits), ..Op::new(text) }), limits }
    }

    /// The argument of `\text`: as written, with `\`-escapes resolved.
    fn text_arg(&mut self) -> Res<String> {
        let raw = self.raw_arg()?;
        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => out.extend(chars.next()),
                '~' => out.push('\u{A0}'),
                '{' | '}' => {}
                _ => out.push(c),
            }
        }
        Ok(out)
    }

    /// `\begin{name} ... \end{name}`, after `\begin`.
    fn environment(&mut self) -> Res<Node> {
        let at = self.pos;
        let name = self.raw_arg()?;
        let base = name.trim_end_matches('*');
        let aligned = matches!(base, "aligned" | "align" | "split" | "alignedat" | "eqnarray");
        let mut table = Table::default();
        match base {
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "smallmatrix" => table.col_gap = vec![Len::em(1.0)],
            "cases" => (table.align, table.col_gap) = (vec![Align::Left], vec![Len::em(1.0)]),
            "gathered" | "gather" => (table.display, table.row_gap) = (true, Len::em(0.3)),
            "array" => {
                let spec = self.raw_arg()?;
                table.align = spec.chars().filter_map(|c| [('l', Align::Left), ('c', Align::Center), ('r', Align::Right)].iter().find(|a| a.0 == c).map(|a| a.1)).collect();
                table.col_gap = vec![Len::em(1.0)];
            }
            _ if aligned => {
                // pairs of columns: right then left, the pairs 2 em apart
                table.align = vec![Align::Right, Align::Left];
                table.col_gap = vec![Len::default(), Len::em(2.0)];
                (table.display, table.row_gap) = (true, Len::em(0.3));
            }
            _ => {
                self.pos = at;
                return self.fail(format!("unknown environment '{name}'"));
            }
        }
        let mut row = Vec::new();
        loop {
            // in `aligned` the cell after `&` continues the one before it
            let continued = aligned && row.len() % 2 == 1;
            let mut cell = self.list(continued.then_some(Class::Ord))?;
            if continued
                && let Some(op) = cell.first_mut().and_then(Node::core_op_mut)
                && op.form.is_none()
            {
                op.form = Some(Form::Infix);
            }
            row.push(Node::row(cell));
            match self.next() {
                Tok::Amp => {}
                Tok::Break => table.rows.push(std::mem::take(&mut row)),
                Tok::Cmd("end") => break,
                _ => return self.fail(format!("\\begin{{{name}}} without \\end{{{name}}}")),
            }
        }
        // a line break before \end makes no row
        if !(row.len() == 1 && row[0] == Node::Row(Vec::new()) && !table.rows.is_empty()) {
            table.rows.push(row);
        }
        if self.raw_arg()? != name {
            return self.fail(format!("\\begin{{{name}}} ends with another \\end"));
        }
        if aligned {
            // every row has the columns of the longest one
            let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
            table.align = (0..columns).map(|c| if c % 2 == 0 { Align::Right } else { Align::Left }).collect();
            table.col_gap = (1..columns).map(|c| Len::em(if c % 2 == 1 { 0.0 } else { 2.0 })).collect();
        }
        let node = Node::Table(table);
        Ok(match base {
            "pmatrix" => Self::fenced("(", vec![node], ")"),
            "bmatrix" => Self::fenced("[", vec![node], "]"),
            "Bmatrix" => Self::fenced("{", vec![node], "}"),
            "vmatrix" => Self::fenced("|", vec![node], "|"),
            "Vmatrix" => Self::fenced("‖", vec![node], "‖"),
            "cases" => Self::fenced("{", vec![node], ""),
            "smallmatrix" => Node::Style(Style { level: Some((true, 1)), ..Style::default() }, Box::new(node)),
            _ => node,
        })
    }
}

/// Is `op` a function name (`\sin`), as made by [`Parser::function`]?
fn is_function(op: &Op) -> bool {
    op.text.chars().next().is_some_and(char::is_alphabetic) && op.form == Some(Form::Prefix)
}

/// The TeX class of a node.
fn class(node: &Node) -> Option<Class> {
    Some(match node {
        Node::Space { .. } => return None,
        Node::Frac { .. } => Class::Inner,
        Node::Row(list) if matches!(list.first(), Some(Node::Op(op)) if op.stretchy == Some(true)) || matches!(list.last(), Some(Node::Op(op)) if op.stretchy == Some(true)) => Class::Inner,
        Node::Style(_, body) => return class(body),
        _ => match node.core_op() {
            Some(op) => opdict::class(op),
            None => Class::Ord,
        },
    })
}

/// Write TeX's spacing rules into a list where MathML's differ: a binary
/// operator with nothing to act on becomes a sign (prefix form), and a
/// function name gets a thin space next to an ordinary atom.
fn fix_spacing(list: &mut [Node], before: Option<Class>) {
    let thin = Some(Len::em(THIN));
    let mut prev = before;
    let mut function: Option<usize> = None;
    for i in 0..list.len() {
        let Some(mut cls) = class(&list[i]) else { continue };
        if cls == Class::Bin && matches!(prev, None | Some(Class::Bin | Class::Rel | Class::Open | Class::Punct | Class::Op)) {
            if let Some(op) = list[i].core_op_mut()
                && op.form.is_none()
            {
                op.form = Some(Form::Prefix);
            }
            cls = Class::Ord;
        }
        if let Some(f) = function.take()
            && matches!(cls, Class::Ord | Class::Op | Class::Inner)
            && let Some(op) = list[f].core_op_mut()
        {
            op.rspace = thin;
        }
        if cls == Class::Op
            && let Some(op) = list[i].core_op_mut()
            && is_function(op)
        {
            if matches!(prev, Some(Class::Ord | Class::Close | Class::Inner | Class::Op | Class::Punct)) {
                op.lspace = thin;
            }
            function = Some(i);
        }
        prev = Some(cls);
    }
}
