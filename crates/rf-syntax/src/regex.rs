//! A small regular expression engine with no backtracking.
//!
//! A pattern is parsed and compiled to a Thompson NFA (a list of
//! instructions). Two machines run it, and neither ever backtracks, so a
//! search is linear in the text:
//!
//! - a **lazy DFA** builds its states while it runs and keeps them in a
//!   [`Cache`]. It answers "is there a match in this text" and "what is
//!   the longest match here" (the tokenizer uses that) at a table lookup
//!   per ASCII character;
//! - a **Pike VM** walks all NFA threads at once. It finds the leftmost
//!   match with Perl's priorities (lazy repeats, the first alternative
//!   wins) and the groups in it. A search runs the DFA first and the VM
//!   only when there is a match.
//!
//! Syntax: literals, `.` (anything but a line break), classes `[a-z_]`,
//! `[^...]`, `\d \w \s \D \W \S`, escapes `\n \t \r \xHH \u{HHHH}`,
//! groups `( )` and `(?: )`, alternation `|`, anchors `^ $ \b \B`, and
//! repeats `* + ? {n} {n,} {n,m}` (add `?` for a lazy repeat).
//! `^` and `$` match at line starts and ends. With
//! [`Options::case_insensitive`] letters match in both cases.
//!
//! ```
//! use rf_syntax::regex::Regex;
//! let re = Regex::new(r"(\w+)@(\w+)\.com").unwrap();
//! let m = re.captures("mail ada@example.com now").unwrap();
//! assert_eq!(m.get(0), Some((5, 20)));
//! assert_eq!(m.text(2, "mail ada@example.com now"), Some("example"));
//! assert_eq!(re.replace_all("a@b.com c@d.com", "$2:$1"), "b:a d:c");
//! ```

use std::collections::HashMap;
use std::fmt;

/// How a pattern is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Letters match in upper and lower case.
    pub case_insensitive: bool,
}

/// Why a pattern could not be compiled: the place (a byte offset in the
/// pattern) and the problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub pos: usize,
    pub msg: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "regex error at {}: {}", self.pos, self.msg)
    }
}

impl std::error::Error for Error {}

/// Most instructions a program may have (a pattern like `a{1000}{1000}` is
/// refused instead of filling the memory).
const MAX_INSTS: usize = 100_000;

/// How deep groups can be inside each other, and how many repeats can
/// follow one atom (`a*?+...`). The parser and the compiler call
/// themselves once per level, so a pattern from outside (the find field)
/// must not choose the depth.
const MAX_GROUP_DEPTH: u32 = 50;
const MAX_REPEATS: u32 = 16;

/// Most syntax nodes the compiler visits. A repeat visits its body once
/// per count, also when the body makes no instruction (`(?:){1000000}`).
const MAX_COMPILE_STEPS: usize = 10 * MAX_INSTS;

// ---- syntax tree -------------------------------------------------------------

/// An assertion: a place that must hold, of no width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    LineStart,
    LineEnd,
    Word,
    NotWord,
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Lit(char),
    /// Sorted, merged ranges of code points.
    Class(Vec<(u32, u32)>),
    /// Any character but `\n`.
    Any,
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Rep { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
    Group(Option<u32>, Box<Node>),
    Look(Look),
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn norm(mut r: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    r.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(r.len());
    for (a, b) in r {
        match out.last_mut() {
            Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn negate(r: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut next = 0u32;
    for &(a, b) in r {
        if a > next {
            out.push((next, a - 1));
        }
        next = b + 1;
    }
    if next <= 0x10FFFF {
        out.push((next, 0x10FFFF));
    }
    out
}

const DIGIT: &[(u32, u32)] = &[(b'0' as u32, b'9' as u32)];
const WORD: &[(u32, u32)] = &[(b'0' as u32, b'9' as u32), (b'A' as u32, b'Z' as u32), (b'_' as u32, b'_' as u32), (b'a' as u32, b'z' as u32), (0xAA, 0x10FFFF)];
const SPACE: &[(u32, u32)] = &[(9, 13), (32, 32), (0xA0, 0xA0), (0x2000, 0x200A), (0x2028, 0x2029), (0x3000, 0x3000)];

/// Add the other case of every letter in the ranges.
fn fold_case(r: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = r.to_vec();
    for &(a, b) in r {
        // ASCII letters as ranges; other letters one by one for small ranges
        for (lo, hi, d) in [(b'a' as u32, b'z' as u32, -32i32), (b'A' as u32, b'Z' as u32, 32)] {
            let (x, y) = (a.max(lo), b.min(hi));
            if x <= y {
                out.push(((x as i32 + d) as u32, (y as i32 + d) as u32));
            }
        }
        if b >= 0x80 && b - a.max(0x80) < 512 {
            for c in (a.max(0x80)..=b).filter_map(char::from_u32) {
                for o in c.to_lowercase().chain(c.to_uppercase()) {
                    out.push((o as u32, o as u32));
                }
            }
        }
    }
    norm(out)
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    groups: u32,
    /// How many groups are open around `pos`.
    depth: u32,
    opts: Options,
}

impl Parser<'_> {
    fn err<T>(&self, msg: &str) -> Result<T, Error> {
        Err(Error { pos: self.pos, msg: msg.to_string() })
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += c.len_utf8();
            true
        } else {
            false
        }
    }

    fn alt(&mut self) -> Result<Node, Error> {
        let mut alts = vec![self.cat()?];
        while self.eat('|') {
            alts.push(self.cat()?);
        }
        Ok(if alts.len() == 1 { alts.pop().unwrap() } else { Node::Alt(alts) })
    }

    fn cat(&mut self) -> Result<Node, Error> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.repeat(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Cat(items),
        })
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        self.src[start..self.pos].parse().ok()
    }

    fn repeat(&mut self, mut node: Node) -> Result<Node, Error> {
        let mut repeats = 0;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => (0, None),
                Some('+') => (1, None),
                Some('?') => (0, Some(1)),
                Some('{') => {
                    let save = self.pos;
                    self.pos += 1;
                    let Some(min) = self.number() else {
                        // not a repeat: a literal brace
                        self.pos = save;
                        return Ok(node);
                    };
                    let max = if self.eat(',') { if self.peek() == Some('}') { None } else { Some(self.number().ok_or(Error { pos: self.pos, msg: "expected a number".into() })?) } } else { Some(min) };
                    if self.peek() != Some('}') {
                        return self.err("expected '}'");
                    }
                    if max.is_some_and(|m| m < min) {
                        return self.err("repeat range is backwards");
                    }
                    (min, max)
                }
                _ => return Ok(node),
            };
            if matches!(node, Node::Look(_) | Node::Empty) {
                return self.err("nothing to repeat");
            }
            repeats += 1;
            if repeats > MAX_REPEATS {
                return self.err("too many repeats in a row");
            }
            self.bump();
            let greedy = !self.eat('?');
            node = Node::Rep { node: Box::new(node), min, max, greedy };
        }
    }

    fn lit(&self, c: char) -> Node {
        if self.opts.case_insensitive && c.is_alphabetic() {
            let r = fold_case(&[(c as u32, c as u32)]);
            if r.len() > 1 || r[0].0 != r[0].1 {
                return Node::Class(r);
            }
        }
        Node::Lit(c)
    }

    fn class_node(&self, r: Vec<(u32, u32)>) -> Node {
        Node::Class(if self.opts.case_insensitive { fold_case(&r) } else { norm(r) })
    }

    fn atom(&mut self) -> Result<Node, Error> {
        let c = self.bump().unwrap();
        Ok(match c {
            '(' => {
                let cap = if self.src[self.pos..].starts_with("?:") {
                    self.pos += 2;
                    None
                } else if self.peek() == Some('?') {
                    return self.err("unknown group kind (only (?: ) is supported)");
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                if self.depth >= MAX_GROUP_DEPTH {
                    return self.err("groups are nested too deep");
                }
                self.depth += 1;
                let inner = self.alt()?;
                self.depth -= 1;
                if !self.eat(')') {
                    return self.err("missing ')'");
                }
                Node::Group(cap, Box::new(inner))
            }
            ')' => return self.err("unmatched ')'"),
            '[' => self.class()?,
            '.' => Node::Any,
            '^' => Node::Look(Look::LineStart),
            '$' => Node::Look(Look::LineEnd),
            '*' | '+' | '?' => return self.err("nothing to repeat"),
            '\\' => match self.bump() {
                Some('b') => Node::Look(Look::Word),
                Some('B') => Node::Look(Look::NotWord),
                Some(e) => match self.escape(e)? {
                    Esc::Char(c) => self.lit(c),
                    Esc::Class(r) => Node::Class(r),
                },
                None => return self.err("pattern ends with '\\'"),
            },
            c => self.lit(c),
        })
    }

    fn hex(&mut self, n: usize) -> Result<char, Error> {
        let braced = self.eat('{');
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) && (braced || self.pos - start < n) {
            self.pos += 1;
        }
        let v = u32::from_str_radix(&self.src[start..self.pos], 16).ok().and_then(char::from_u32);
        if braced && !self.eat('}') {
            return self.err("expected '}'");
        }
        v.map_or_else(|| self.err("bad hex escape"), Ok)
    }

    fn escape(&mut self, e: char) -> Result<Esc, Error> {
        Ok(match e {
            'd' => Esc::Class(DIGIT.to_vec()),
            'D' => Esc::Class(negate(DIGIT)),
            'w' => Esc::Class(WORD.to_vec()),
            'W' => Esc::Class(negate(WORD)),
            's' => Esc::Class(SPACE.to_vec()),
            'S' => Esc::Class(negate(SPACE)),
            'n' => Esc::Char('\n'),
            't' => Esc::Char('\t'),
            'r' => Esc::Char('\r'),
            'f' => Esc::Char('\x0C'),
            'v' => Esc::Char('\x0B'),
            '0' => Esc::Char('\0'),
            'x' => Esc::Char(self.hex(2)?),
            'u' => Esc::Char(self.hex(4)?),
            c if c.is_ascii_alphanumeric() => return self.err("unknown escape"),
            c => Esc::Char(c),
        })
    }

    fn class(&mut self) -> Result<Node, Error> {
        let neg = self.eat('^');
        let mut r = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.bump() else { return self.err("missing ']'") };
            if c == ']' && !first {
                break;
            }
            first = false;
            let lo = match c {
                '\\' => {
                    let e = self.escape(self.peek().ok_or(Error { pos: self.pos, msg: "missing ']'".into() })?)?;
                    self.bump();
                    match e {
                        Esc::Char(c) => c,
                        Esc::Class(cr) => {
                            r.extend(cr);
                            continue;
                        }
                    }
                }
                c => c,
            };
            // a range a-z (a '-' before ']' is a literal)
            if self.peek() == Some('-') && !self.src[self.pos + 1..].starts_with(']') && self.pos + 1 < self.src.len() {
                self.bump();
                let hi = match self.bump() {
                    Some('\\') => match self.escape(self.peek().unwrap_or('\\'))? {
                        Esc::Char(c) => {
                            self.bump();
                            c
                        }
                        Esc::Class(_) => return self.err("a class cannot end a range"),
                    },
                    Some(c) => c,
                    None => return self.err("missing ']'"),
                };
                if hi < lo {
                    return self.err("class range is backwards");
                }
                r.push((lo as u32, hi as u32));
            } else {
                r.push((lo as u32, lo as u32));
            }
        }
        let n = self.class_node(r);
        Ok(match n {
            Node::Class(r) if neg => Node::Class(negate(&r)),
            n => n,
        })
    }
}

enum Esc {
    Char(char),
    Class(Vec<(u32, u32)>),
}

fn parse(pattern: &str, opts: Options) -> Result<(Node, u32), Error> {
    let mut p = Parser { src: pattern, pos: 0, groups: 0, depth: 0, opts };
    let n = p.alt()?;
    if p.pos < pattern.len() {
        return p.err("unmatched ')'");
    }
    Ok((n, p.groups))
}

// ---- program -----------------------------------------------------------------

#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Class(Box<[(u32, u32)]>),
    Any,
    /// Go on at both; the first is preferred.
    Split(u32, u32),
    Jmp(u32),
    /// Note the position in capture slot n.
    Save(u32),
    Look(Look),
    /// A match of rule n.
    Match(u32),
}

impl Inst {
    #[inline]
    fn eats(&self, c: char) -> bool {
        match self {
            Inst::Char(x) => *x == c,
            Inst::Any => c != '\n',
            Inst::Class(r) => {
                let c = c as u32;
                // short classes are scanned, long ones searched
                if r.len() <= 8 { r.iter().any(|&(a, b)| a <= c && c <= b) } else { r.binary_search_by(|&(a, b)| if b < c { std::cmp::Ordering::Less } else if a > c { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }).is_ok() }
            }
            _ => false,
        }
    }
}

/// A compiled NFA. One program can hold several rules (the tokenizer):
/// each ends in its own `Match`.
#[derive(Clone, Debug)]
pub struct Prog {
    insts: Vec<Inst>,
    /// Capture slots (two per group, group 0 being the whole match).
    slots: usize,
}

struct Compiler {
    insts: Vec<Inst>,
    /// Syntax nodes visited so far.
    steps: usize,
}

impl Compiler {
    fn push(&mut self, i: Inst) -> Result<u32, Error> {
        if self.insts.len() >= MAX_INSTS {
            return Err(Error { pos: 0, msg: "pattern too large".into() });
        }
        self.insts.push(i);
        Ok(self.insts.len() as u32 - 1)
    }

    fn pc(&self) -> u32 {
        self.insts.len() as u32
    }

    fn node(&mut self, n: &Node) -> Result<(), Error> {
        self.steps += 1;
        if self.steps > MAX_COMPILE_STEPS {
            return Err(Error { pos: 0, msg: "pattern too large".into() });
        }
        match n {
            Node::Empty => {}
            Node::Lit(c) => {
                self.push(Inst::Char(*c))?;
            }
            Node::Class(r) => {
                self.push(Inst::Class(r.clone().into_boxed_slice()))?;
            }
            Node::Any => {
                self.push(Inst::Any)?;
            }
            Node::Look(l) => {
                self.push(Inst::Look(*l))?;
            }
            Node::Cat(v) => {
                for x in v {
                    self.node(x)?;
                }
            }
            Node::Group(cap, inner) => {
                if let Some(k) = cap {
                    self.push(Inst::Save(2 * k))?;
                }
                self.node(inner)?;
                if let Some(k) = cap {
                    self.push(Inst::Save(2 * k + 1))?;
                }
            }
            Node::Alt(v) => {
                let mut ends = Vec::new();
                for (i, x) in v.iter().enumerate() {
                    if i + 1 < v.len() {
                        let split = self.push(Inst::Split(0, 0))?;
                        self.node(x)?;
                        ends.push(self.push(Inst::Jmp(0))?);
                        let next = self.pc();
                        self.insts[split as usize] = Inst::Split(split + 1, next);
                    } else {
                        self.node(x)?;
                    }
                }
                let end = self.pc();
                for e in ends {
                    self.insts[e as usize] = Inst::Jmp(end);
                }
            }
            Node::Rep { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.node(node)?;
                }
                let split = |a: u32, b: u32| if *greedy { Inst::Split(a, b) } else { Inst::Split(b, a) };
                match max {
                    None => {
                        // L: split(body, out); body; jmp L
                        let l = self.push(Inst::Split(0, 0))?;
                        self.node(node)?;
                        self.push(Inst::Jmp(l))?;
                        let out = self.pc();
                        self.insts[l as usize] = split(l + 1, out);
                    }
                    Some(m) => {
                        let mut holes = Vec::new();
                        for _ in *min..*m {
                            holes.push(self.push(Inst::Split(0, 0))?);
                            self.node(node)?;
                        }
                        let out = self.pc();
                        for h in holes {
                            self.insts[h as usize] = split(h + 1, out);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl Prog {
    /// One program for several patterns: a match tells which one matched
    /// (the lowest index when several match the same text). Patterns have
    /// no groups here.
    pub fn rules(patterns: &[&str], opts: Options) -> Result<Prog, Error> {
        let nodes = patterns.iter().map(|p| parse(p, opts).map(|(n, _)| n)).collect::<Result<Vec<_>, _>>()?;
        Prog::build(&nodes, 0)
    }

    fn build(nodes: &[Node], groups: u32) -> Result<Prog, Error> {
        let mut c = Compiler { insts: Vec::new(), steps: 0 };
        let mut ends = Vec::new();
        for (i, n) in nodes.iter().enumerate() {
            let split = if i + 1 < nodes.len() { Some(c.push(Inst::Split(0, 0))?) } else { None };
            if groups > 0 || nodes.len() == 1 {
                c.push(Inst::Save(0))?;
                c.node(n)?;
                c.push(Inst::Save(1))?;
            } else {
                c.node(n)?;
            }
            c.push(Inst::Match(i as u32))?;
            if let Some(s) = split {
                let next = c.pc();
                c.insts[s as usize] = Inst::Split(s + 1, next);
            }
            ends.push(c.pc());
        }
        Ok(Prog { insts: c.insts, slots: 2 * (groups as usize + 1) })
    }

    /// The longest match that starts at `at` (the earlier rule on a tie):
    /// (end, rule). Empty matches do not count. `text` is one line.
    pub fn longest_at(&self, cache: &mut Cache, text: &str, at: usize) -> Option<(usize, u32)> {
        let dfa = cache.dfa_for(self, false);
        let mut s = dfa.start(self, flags_at(text, at));
        let mut best = None;
        let bytes = text.as_bytes();
        let mut i = at;
        loop {
            let (c, len) = if i < bytes.len() {
                let b = bytes[i];
                if b < 0x80 { (Some(b as char), 1) } else { text[i..].chars().next().map_or((None, 0), |c| (Some(c), c.len_utf8())) }
            } else {
                (None, 0)
            };
            let (next, rule) = dfa.step(self, s, c);
            if rule != NO_MATCH && i > at {
                best = Some((i, rule));
            }
            if next == DEAD || c.is_none() {
                return best;
            }
            s = next;
            i += len;
        }
    }

    /// True when some match starts at or after `at` in `text`.
    fn has_match(&self, cache: &mut Cache, text: &str, at: usize) -> bool {
        let dfa = cache.dfa_for(self, true);
        let mut s = dfa.start(self, flags_at(text, at));
        let bytes = text.as_bytes();
        let mut i = at;
        loop {
            let (c, len) = if i < bytes.len() {
                let b = bytes[i];
                if b < 0x80 { (Some(b as char), 1) } else { text[i..].chars().next().map_or((None, 0), |c| (Some(c), c.len_utf8())) }
            } else {
                (None, 0)
            };
            let (next, rule) = dfa.step(self, s, c);
            if rule != NO_MATCH {
                return true;
            }
            if next == DEAD || c.is_none() {
                return false;
            }
            s = next;
            i += len;
        }
    }
}

// ---- lazy DFA ----------------------------------------------------------------

const NO_MATCH: u32 = u32::MAX;
const DEAD: u32 = u32::MAX;
const UNKNOWN: u64 = u64::MAX;
/// Transitions per state: ASCII, then the end of the text.
const STRIDE: usize = 129;
/// Most states kept; more and the cache starts over.
const MAX_STATES: usize = 4096;

/// Flags of a position: the character before it is a word character; it
/// is a line start.
const F_WORD: u8 = 1;
const F_START: u8 = 2;

fn flags_at(text: &str, at: usize) -> u8 {
    let prev = text[..at].chars().next_back();
    (prev.is_some_and(is_word) as u8 * F_WORD) | ((prev.is_none() || prev == Some('\n')) as u8 * F_START)
}

fn look_holds(l: Look, flags: u8, next: Option<char>) -> bool {
    match l {
        Look::LineStart => flags & F_START != 0,
        Look::LineEnd => next.is_none_or(|c| c == '\n'),
        Look::Word => (flags & F_WORD != 0) != next.is_some_and(is_word),
        Look::NotWord => (flags & F_WORD != 0) == next.is_some_and(is_word),
    }
}

#[derive(Default)]
struct Dfa {
    /// Each state's NFA instructions (sorted) and flags.
    states: Vec<(Box<[u32]>, u8)>,
    map: HashMap<(Box<[u32]>, u8), u32>,
    /// `STRIDE` transitions per state: next state and matched rule, packed.
    trans: Vec<u64>,
    starts: [u32; 4],
    /// Restart at every position (a search, not a match at one place).
    unanchored: bool,
    /// Scratch.
    stack: Vec<u32>,
    seen: Vec<bool>,
    set: Vec<u32>,
}

impl Dfa {
    fn new(unanchored: bool) -> Dfa {
        Dfa { starts: [DEAD; 4], unanchored, ..Dfa::default() }
    }

    fn clear(&mut self) {
        self.states.clear();
        self.map.clear();
        self.trans.clear();
        self.starts = [DEAD; 4];
    }

    /// Follow empty moves from `pc` into `self.set`. With `ctx` the
    /// assertions are checked and followed; without, they stay in the set.
    fn close(&mut self, prog: &Prog, pc: u32, ctx: Option<(u8, Option<char>)>) {
        self.stack.push(pc);
        while let Some(pc) = self.stack.pop() {
            if std::mem::replace(&mut self.seen[pc as usize], true) {
                continue;
            }
            match &prog.insts[pc as usize] {
                Inst::Split(a, b) => {
                    self.stack.push(*b);
                    self.stack.push(*a);
                }
                Inst::Jmp(a) => self.stack.push(*a),
                Inst::Save(_) => self.stack.push(pc + 1),
                Inst::Look(l) => match ctx {
                    Some((f, next)) => {
                        if look_holds(*l, f, next) {
                            self.stack.push(pc + 1);
                        }
                    }
                    None => self.set.push(pc),
                },
                _ => self.set.push(pc),
            }
        }
    }

    fn intern(&mut self, pcs: Box<[u32]>, flags: u8) -> u32 {
        if pcs.is_empty() {
            return DEAD;
        }
        let key = (pcs, flags);
        if let Some(&id) = self.map.get(&key) {
            return id;
        }
        let id = self.states.len() as u32;
        self.states.push(key.clone());
        self.map.insert(key, id);
        self.trans.resize(self.trans.len() + STRIDE, UNKNOWN);
        id
    }

    fn start(&mut self, prog: &Prog, flags: u8) -> u32 {
        if self.seen.len() != prog.insts.len() {
            self.seen = vec![false; prog.insts.len()];
        }
        let s = self.starts[flags as usize];
        if s != DEAD {
            return s;
        }
        if self.states.len() >= MAX_STATES {
            self.clear();
        }
        self.set.clear();
        self.close(prog, 0, None);
        let pcs = self.take_set();
        let s = self.intern(pcs, flags);
        self.starts[flags as usize] = s;
        s
    }

    fn take_set(&mut self) -> Box<[u32]> {
        for &pc in &self.set {
            self.seen[pc as usize] = false;
        }
        // (the assertion checks and empty moves marked more; clear all)
        self.seen.iter_mut().for_each(|s| *s = false);
        let mut v = std::mem::take(&mut self.set);
        v.sort_unstable();
        v.dedup();
        let b = v.clone().into_boxed_slice();
        v.clear();
        self.set = v;
        b
    }

    /// One step on `c` (None: the end of the text): the next state and
    /// the rule that matched before `c`.
    #[inline]
    fn step(&mut self, prog: &Prog, s: u32, c: Option<char>) -> (u32, u32) {
        let slot = match c {
            Some(c) if (c as u32) < 128 => Some(c as usize),
            None => Some(128),
            _ => None,
        };
        if let Some(k) = slot {
            let t = self.trans[s as usize * STRIDE + k];
            if t != UNKNOWN {
                return ((t >> 32) as u32, t as u32);
            }
        }
        let (next, rule) = self.compute(prog, s, c);
        // a new state may have cleared the cache; then `s` is gone
        if let Some(k) = slot
            && (s as usize) < self.states.len()
        {
            self.trans[s as usize * STRIDE + k] = ((next as u64) << 32) | rule as u64;
        }
        (next, rule)
    }

    fn compute(&mut self, prog: &Prog, s: u32, c: Option<char>) -> (u32, u32) {
        let (pcs, flags) = self.states[s as usize].clone();
        // assertions see the next character now
        self.set.clear();
        for &pc in pcs.iter() {
            self.close(prog, pc, Some((flags, c)));
        }
        let live = self.take_set();
        let mut rule = NO_MATCH;
        let mut eats = Vec::new();
        for &pc in live.iter() {
            match &prog.insts[pc as usize] {
                Inst::Match(r) => rule = rule.min(*r),
                i => {
                    if let Some(c) = c
                        && i.eats(c)
                    {
                        eats.push(pc + 1);
                    }
                }
            }
        }
        let Some(c) = c else { return (DEAD, rule) };
        self.set.clear();
        for pc in eats {
            self.close(prog, pc, None);
        }
        if self.unanchored {
            self.close(prog, 0, None);
        }
        let pcs = self.take_set();
        let nflags = (is_word(c) as u8 * F_WORD) | ((c == '\n') as u8 * F_START);
        if self.states.len() >= MAX_STATES {
            self.clear();
        }
        (self.intern(pcs, nflags), rule)
    }
}

/// The mutable part of matching: the lazy DFA's states and the Pike VM's
/// scratch space. Keep one per regex (or per tokenizer) and reuse it.
#[derive(Default)]
pub struct Cache {
    anchored: Option<Dfa>,
    search: Option<Dfa>,
    /// The program the DFAs belong to (by address and size).
    owner: (usize, usize),
}

impl Cache {
    pub fn new() -> Cache {
        Cache::default()
    }

    fn dfa_for(&mut self, prog: &Prog, unanchored: bool) -> &mut Dfa {
        let owner = (prog.insts.as_ptr() as usize, prog.insts.len());
        if self.owner != owner {
            *self = Cache { owner, ..Cache::default() };
        }
        let d = if unanchored { &mut self.search } else { &mut self.anchored };
        d.get_or_insert_with(|| Dfa::new(unanchored))
    }
}

// ---- Pike VM -----------------------------------------------------------------

struct Threads {
    /// Sparse set of instructions.
    dense: Vec<u32>,
    sparse: Vec<u32>,
    /// Capture slots per instruction.
    caps: Vec<usize>,
}

impl Threads {
    fn new(n: usize, slots: usize) -> Threads {
        Threads { dense: Vec::with_capacity(n), sparse: vec![0; n], caps: vec![NONE; n * slots] }
    }

    fn contains(&self, pc: u32) -> bool {
        let i = self.sparse[pc as usize] as usize;
        i < self.dense.len() && self.dense[i] == pc
    }

    fn insert(&mut self, pc: u32) {
        self.sparse[pc as usize] = self.dense.len() as u32;
        self.dense.push(pc);
    }
}

const NONE: usize = usize::MAX;

enum Frame {
    Explore(u32),
    Restore(usize, usize),
}

impl Prog {
    #[allow(clippy::too_many_arguments)]
    fn add(&self, list: &mut Threads, stack: &mut Vec<Frame>, pc: u32, caps: &mut [usize], at: usize, flags: u8, next: Option<char>) {
        let n = self.slots;
        stack.push(Frame::Explore(pc));
        while let Some(f) = stack.pop() {
            match f {
                Frame::Restore(s, v) => caps[s] = v,
                Frame::Explore(pc) => {
                    if list.contains(pc) {
                        continue;
                    }
                    list.insert(pc);
                    match &self.insts[pc as usize] {
                        Inst::Split(a, b) => {
                            stack.push(Frame::Explore(*b));
                            stack.push(Frame::Explore(*a));
                        }
                        Inst::Jmp(a) => stack.push(Frame::Explore(*a)),
                        Inst::Save(s) => {
                            let s = *s as usize;
                            if s < n {
                                stack.push(Frame::Restore(s, caps[s]));
                                caps[s] = at;
                            }
                            stack.push(Frame::Explore(pc + 1));
                        }
                        Inst::Look(l) => {
                            if look_holds(*l, flags, next) {
                                stack.push(Frame::Explore(pc + 1));
                            }
                        }
                        _ => list.caps[pc as usize * n..pc as usize * n + n].copy_from_slice(caps),
                    }
                }
            }
        }
    }

    /// The leftmost match at or after `start` with its capture slots.
    fn pike(&self, text: &str, start: usize) -> Option<Vec<usize>> {
        let n = self.slots;
        let len = self.insts.len();
        let (mut clist, mut nlist) = (Threads::new(len, n), Threads::new(len, n));
        let mut stack = Vec::new();
        let mut caps = vec![NONE; n];
        let mut found: Option<Vec<usize>> = None;
        let mut at = start;
        let mut flags = flags_at(text, start);
        loop {
            let c = text[at..].chars().next();
            if found.is_none() {
                caps.iter_mut().for_each(|x| *x = NONE);
                self.add(&mut clist, &mut stack, 0, &mut caps, at, flags, c);
            }
            if clist.dense.is_empty() {
                break;
            }
            let next_at = at + c.map_or(0, char::len_utf8);
            let nflags = c.map_or(0, |c| (is_word(c) as u8 * F_WORD) | ((c == '\n') as u8 * F_START));
            let after = c.and_then(|_| text[next_at..].chars().next());
            for i in 0..clist.dense.len() {
                let pc = clist.dense[i];
                let inst = &self.insts[pc as usize];
                if let Inst::Match(_) = inst {
                    found = Some(clist.caps[pc as usize * n..pc as usize * n + n].to_vec());
                    // threads after this one have a lower priority
                    break;
                }
                if let Some(c) = c
                    && inst.eats(c)
                {
                    caps.copy_from_slice(&clist.caps[pc as usize * n..pc as usize * n + n]);
                    self.add(&mut nlist, &mut stack, pc + 1, &mut caps, next_at, nflags, after);
                }
            }
            if c.is_none() {
                break;
            }
            std::mem::swap(&mut clist, &mut nlist);
            nlist.dense.clear();
            at = next_at;
            flags = nflags;
        }
        found
    }
}

// ---- the public regex ------------------------------------------------------------

/// A compiled pattern. It is immutable and can be shared between threads;
/// the search state lives in a [`Cache`].
#[derive(Clone, Debug)]
pub struct Regex {
    prog: Prog,
    /// The pattern is plain text: searched with `str::find`.
    literal: Option<String>,
    groups: usize,
}

/// A match and its groups (byte ranges in the text searched).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captures {
    slots: Vec<usize>,
}

impl Captures {
    /// Group `i` (0: the whole match), or None when it took no part.
    pub fn get(&self, i: usize) -> Option<(usize, usize)> {
        let (a, b) = (*self.slots.get(2 * i)?, *self.slots.get(2 * i + 1)?);
        (a != NONE && b != NONE).then_some((a, b))
    }

    /// The text of group `i`.
    pub fn text<'t>(&self, i: usize, text: &'t str) -> Option<&'t str> {
        self.get(i).map(|(a, b)| &text[a..b])
    }

    /// Number of groups, group 0 included.
    pub fn len(&self) -> usize {
        self.slots.len() / 2
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

/// Plain text with no regex syntax in it, if `node` is that.
fn literal_of(node: &Node) -> Option<String> {
    match node {
        Node::Lit(c) => Some(c.to_string()),
        Node::Cat(v) => v.iter().map(|n| if let Node::Lit(c) = n { Some(*c) } else { None }).collect(),
        _ => None,
    }
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, Error> {
        Regex::with_options(pattern, Options::default())
    }

    pub fn with_options(pattern: &str, opts: Options) -> Result<Regex, Error> {
        let (node, groups) = parse(pattern, opts)?;
        let literal = literal_of(&node).filter(|l| !l.is_empty());
        let prog = Prog::build(&[node], groups)?;
        Ok(Regex { prog, literal, groups: groups as usize })
    }

    /// A regex that matches `text` as it is.
    pub fn literal(text: &str, opts: Options) -> Regex {
        Regex::with_options(&escape(text), opts).expect("an escaped pattern compiles")
    }

    /// Number of groups, group 0 (the whole match) included.
    pub fn group_count(&self) -> usize {
        self.groups + 1
    }

    /// The leftmost match at or after `start`: its byte range.
    pub fn find_at(&self, cache: &mut Cache, text: &str, start: usize) -> Option<(usize, usize)> {
        if let Some(l) = &self.literal {
            return text[start..].find(l.as_str()).map(|i| (start + i, start + i + l.len()));
        }
        self.captures_at(cache, text, start).and_then(|c| c.get(0))
    }

    /// Like [`Regex::find_at`], with the groups.
    pub fn captures_at(&self, cache: &mut Cache, text: &str, start: usize) -> Option<Captures> {
        if let Some(l) = &self.literal {
            let i = start + text[start..].find(l.as_str())?;
            return Some(Captures { slots: vec![i, i + l.len()] });
        }
        if !self.prog.has_match(cache, text, start) {
            return None;
        }
        self.prog.pike(text, start).map(|slots| Captures { slots })
    }

    pub fn is_match(&self, text: &str) -> bool {
        match &self.literal {
            Some(l) => text.contains(l.as_str()),
            None => self.prog.has_match(&mut Cache::new(), text, 0),
        }
    }

    pub fn find(&self, text: &str) -> Option<(usize, usize)> {
        self.find_at(&mut Cache::new(), text, 0)
    }

    pub fn captures(&self, text: &str) -> Option<Captures> {
        self.captures_at(&mut Cache::new(), text, 0)
    }

    /// Every match, left to right, not overlapping. An empty match moves
    /// on by one character.
    pub fn find_iter<'r, 't>(&'r self, cache: &'r mut Cache, text: &'t str) -> impl Iterator<Item = (usize, usize)> + use<'r, 't> {
        let mut at = Some(0);
        std::iter::from_fn(move || {
            let start = at?;
            let (a, b) = self.find_at(cache, text, start)?;
            at = if b > a { Some(b) } else { text[b..].chars().next().map(|c| b + c.len_utf8()) };
            Some((a, b))
        })
    }

    /// Replace every match with `template` ([`expand`] syntax).
    pub fn replace_all(&self, text: &str, template: &str) -> String {
        let mut cache = Cache::new();
        let mut out = String::new();
        let mut last = 0;
        let mut at = 0;
        while at <= text.len() {
            let Some(c) = self.captures_at(&mut cache, text, at) else { break };
            let (a, b) = c.get(0).unwrap();
            out.push_str(&text[last..a]);
            expand(template, &c, text, &mut out);
            last = b;
            at = if b > a { b } else { b + text[b..].chars().next().map_or(1, char::len_utf8) };
        }
        out.push_str(&text[last.min(text.len())..]);
        out
    }
}

/// Write the replacement `template` for a match: `$0`..`$9` and `${n}`
/// are groups (empty when a group took no part), `$$` is a dollar sign.
pub fn expand(template: &str, caps: &Captures, text: &str, out: &mut String) {
    let mut rest = template;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let (n, used) = if let Some(r) = rest.strip_prefix('{') {
            match r.find('}') {
                Some(e) => (r[..e].parse::<usize>().ok(), e + 2),
                None => (None, 0),
            }
        } else if rest.starts_with('$') {
            out.push('$');
            rest = &rest[1..];
            continue;
        } else {
            let d = rest.bytes().take_while(u8::is_ascii_digit).count().min(1);
            (rest[..d].parse().ok(), d)
        };
        match n {
            Some(n) => {
                out.push_str(caps.text(n, text).unwrap_or(""));
                rest = &rest[used..];
            }
            None => out.push('$'),
        }
    }
    out.push_str(rest);
}

/// `text` with every regex special character escaped.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(p: &str, t: &str) -> Option<(usize, usize)> {
        Regex::new(p).unwrap().find(t)
    }

    #[test]
    fn literals_classes_and_repeats() {
        assert_eq!(find("abc", "xxabcx"), Some((2, 5)));
        assert_eq!(find("a.c", "a\nc abc"), Some((4, 7)));
        assert_eq!(find("[0-9]+", "ab 123 4"), Some((3, 6)));
        assert_eq!(find("[^a-z ]+", "ab C1 d"), Some((3, 5)));
        assert_eq!(find(r"\d{2,3}", "1 1234"), Some((2, 5)));
        assert_eq!(find(r"\d{2}", "1 1234"), Some((2, 4)));
        assert_eq!(find(r"\d{2,}", "1 12345 6"), Some((2, 7)));
        assert_eq!(find("colou?r", "color colour"), Some((0, 5)));
        assert_eq!(find(r"\w+\s*=", "let  x  = 1"), Some((5, 9)));
        assert_eq!(find("[]a]+", "x]a]"), Some((1, 4)));
        assert_eq!(find("[a-]+", "x-a-"), Some((1, 4)));
        assert_eq!(find(r"\x41\u{263A}", "A☺"), Some((0, 4)));
        assert_eq!(find("é+", "aééb"), Some((1, 5)));
        assert_eq!(find("x*", "abc"), Some((0, 0)));
    }

    #[test]
    fn alternation_groups_and_priorities() {
        // the first alternative wins (Perl), not the longest
        assert_eq!(find("a|ab", "ab"), Some((0, 1)));
        assert_eq!(find("(?:ab|cd)+", "xabcdab!"), Some((1, 7)));
        // lazy and greedy repeats
        assert_eq!(find("<.+>", "<a><b>"), Some((0, 6)));
        assert_eq!(find("<.+?>", "<a><b>"), Some((0, 3)));
        let re = Regex::new(r"(a+)(b)?").unwrap();
        let c = re.captures("xaab").unwrap();
        assert_eq!((c.get(0), c.get(1), c.get(2)), (Some((1, 4)), Some((1, 3)), Some((3, 4))));
        let c = re.captures("xa").unwrap();
        assert_eq!(c.get(2), None);
        // nested empty loops end
        assert_eq!(find("(a*)*b", "aab"), Some((0, 3)));
        assert_eq!(find("(a|)*c", "aac"), Some((0, 3)));
    }

    #[test]
    fn anchors_and_word_bounds() {
        assert_eq!(find("^ab", "ab ab"), Some((0, 2)));
        assert_eq!(find("^b", "ab"), None);
        assert_eq!(find("b$", "ab ab"), Some((4, 5)));
        assert_eq!(find("^x$", "a\nx\nb"), Some((2, 3)));
        assert_eq!(find(r"\bin\b", "inside in"), Some((7, 9)));
        assert_eq!(find(r"\Bin", "in pin"), Some((4, 6)));
        // a search that starts inside the text sees the character before
        let re = Regex::new(r"\bx").unwrap();
        assert_eq!(re.find_at(&mut Cache::new(), "ax x", 1), Some((3, 4)));
    }

    #[test]
    fn case_insensitive() {
        let re = Regex::with_options("hello [a-c]+", Options { case_insensitive: true }).unwrap();
        assert_eq!(re.find("say HeLLo ABCa"), Some((4, 14)));
        let re = Regex::with_options("ÉTÉ", Options { case_insensitive: true }).unwrap();
        assert_eq!(re.find("un été"), Some((3, 8)));
    }

    #[test]
    fn errors() {
        for bad in ["(a", "a)", "[a", "*a", "a{3,1}", "\\", r"\q", "(?=a)", "[z-a]"] {
            assert!(Regex::new(bad).is_err(), "{bad} should fail");
        }
        assert!(Regex::new("a{2").is_err());
        // a brace that is no repeat is a literal
        assert_eq!(find("a{b", "xa{b"), Some((1, 4)));
        assert!(Regex::new("(a{1000}){1000}").is_err(), "too large");
    }

    #[test]
    fn replace_and_iterate() {
        let re = Regex::new(r"(\w+)=(\d+)").unwrap();
        assert_eq!(re.replace_all("a=1, bb=22", "$2->$1 ($$) ${1}!"), "1->a ($) a!, 22->bb ($) bb!");
        let re = Regex::new("o").unwrap();
        let mut c = Cache::new();
        assert_eq!(re.find_iter(&mut c, "foo boo").collect::<Vec<_>>(), vec![(1, 2), (2, 3), (5, 6), (6, 7)]);
        let re = Regex::new("x*").unwrap();
        assert_eq!(re.find_iter(&mut c, "ab").count(), 3);
        assert_eq!(re.replace_all("ab", "-"), "-a-b-");
        assert_eq!(escape("a.b*c"), r"a\.b\*c");
        assert_eq!(Regex::literal("1+1", Options::default()).find("x 1+1"), Some((2, 5)));
    }

    #[test]
    fn longest_match_of_rules() {
        let p = Prog::rules(&["[a-z]+", "if", r"\d+(\.\d+)?", "=|==", r"\s+"], Options::default()).unwrap();
        let mut c = Cache::new();
        let t = "if iffy == 3.25";
        // a tie goes to the earlier rule; longer wins
        assert_eq!(p.longest_at(&mut c, t, 0), Some((2, 0)));
        assert_eq!(p.longest_at(&mut c, t, 3), Some((7, 0)));
        assert_eq!(p.longest_at(&mut c, t, 8), Some((10, 3)));
        assert_eq!(p.longest_at(&mut c, t, 11), Some((15, 2)));
        assert_eq!(p.longest_at(&mut c, "!", 0), None);
    }

    #[test]
    fn dfa_and_vm_agree() {
        // a small random check: the DFA says there is a match exactly when
        // the VM finds one
        let pats = ["a(b|c)*d", r"\bab", "x$", "^a+", "(ab)+?c", "[^ab]{2}", "a|b|", r"\w\W"];
        let alphabet = ['a', 'b', 'c', 'd', 'x', ' ', 'é'];
        let mut seed = 12345u32;
        for p in pats {
            let re = Regex::new(p).unwrap();
            let mut cache = Cache::new();
            for _ in 0..300 {
                let mut s = String::new();
                for _ in 0..(seed % 9) {
                    seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                    s.push(alphabet[(seed >> 16) as usize % alphabet.len()]);
                }
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                let dfa = re.prog.has_match(&mut cache, &s, 0);
                let vm = re.prog.pike(&s, 0).is_some();
                assert_eq!(dfa, vm, "{p} on {s:?}");
            }
        }
    }
}
