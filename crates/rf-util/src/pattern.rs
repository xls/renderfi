//! A small, safe regular expression subset for the `pattern` rule of a
//! form field (renderfi's HTML preset and rf-app-kit's forms).
//!
//! Like HTML's `pattern`, the whole text must match (`^(?:...)$`).
//!
//! | syntax | means |
//! |---|---|
//! | `abc` | these characters |
//! | `.` | any character but a line break |
//! | `[abc]`, `[a-z0-9_]`, `[^...]` | one character of a class (or not of it) |
//! | `\d` `\w` `\s` (`\D` `\W` `\S`) | a digit, a word character (`a-z A-Z 0-9 _`), a space (or not) |
//! | `\.` `\\` `\(` ... | the character itself (any punctuation can be escaped) |
//! | `\n` `\t` | a line break, a tab |
//! | `*` `+` `?` | 0 or more, 1 or more, 0 or 1 of what is before |
//! | `{n}` `{n,}` `{n,m}` | n, n or more, n to m (at most 1000) |
//! | `a\|b` | either side |
//! | `(...)`, `(?:...)` | a group |
//! | `^` `$` | the start, the end |
//!
//! Not supported: back references, look-around, named groups, flags,
//! Unicode classes. Lazy quantifiers (`*?`) are allowed and mean the same
//! as greedy ones, because the whole text must match anyway.
//!
//! It is safe for any pattern and any text: matching runs all possible
//! paths at once (a Pike VM), so it takes time in proportion to the text
//! length times the pattern size, never more. Patterns are limited to
//! 10,000 compiled steps.

use std::fmt;

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Pattern {
    prog: Vec<Inst>,
    classes: Vec<Class>,
}

/// Why a pattern does not compile: what is wrong and where (character index).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternError {
    pub at: usize,
    pub message: String,
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "pattern, character {}: {}", self.at + 1, self.message)
    }
}

impl std::error::Error for PatternError {}

const MAX_REPEAT: u32 = 1000;
const MAX_PROGRAM: usize = 10_000;

#[derive(Clone, Debug)]
struct Class {
    ranges: Vec<(char, char)>,
    negated: bool,
}

impl Class {
    fn matches(&self, c: char) -> bool {
        self.ranges.iter().any(|&(a, b)| a <= c && c <= b) != self.negated
    }
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Start,
    End,
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, u32, Option<u32>),
}

#[derive(Clone, Copy, Debug)]
enum Inst {
    Char(char),
    Any,
    Class(usize),
    Split(usize, usize),
    Jmp(usize),
    Start,
    End,
    Match,
}

impl Pattern {
    /// Compile a pattern.
    pub fn new(src: &str) -> Result<Pattern, PatternError> {
        let chars: Vec<char> = src.chars().collect();
        let mut p = Parser { s: &chars, i: 0 };
        let node = p.alt()?;
        if p.i < chars.len() {
            return Err(p.err("')' without '('"));
        }
        let mut c = Compiler { prog: Vec::new(), classes: Vec::new() };
        c.emit(&node).map_err(|message| PatternError { at: 0, message })?;
        c.prog.push(Inst::Match);
        Ok(Pattern { prog: c.prog, classes: c.classes })
    }

    /// True if the whole text matches.
    pub fn matches(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let n = self.prog.len();
        let mut clist = Threads::new(n);
        let mut nlist = Threads::new(n);
        clist.add(&self.prog, 0, 0, chars.len());
        for (i, &c) in chars.iter().enumerate() {
            if clist.list.is_empty() {
                return false;
            }
            nlist.clear();
            for k in 0..clist.list.len() {
                let pc = clist.list[k];
                let ok = match self.prog[pc] {
                    Inst::Char(x) => x == c,
                    Inst::Any => c != '\n',
                    Inst::Class(ci) => self.classes[ci].matches(c),
                    _ => false,
                };
                if ok {
                    nlist.add(&self.prog, pc + 1, i + 1, chars.len());
                }
            }
            std::mem::swap(&mut clist, &mut nlist);
        }
        clist.list.iter().any(|&pc| matches!(self.prog[pc], Inst::Match))
    }
}

/// The threads at one text position: a sparse set of program counters.
struct Threads {
    list: Vec<usize>,
    /// `on[pc] == round`: pc was reached at this position (jumps and splits too).
    on: Vec<u32>,
    round: u32,
    stack: Vec<usize>,
}

impl Threads {
    fn new(n: usize) -> Threads {
        Threads { list: Vec::with_capacity(n), on: vec![0; n], round: 1, stack: Vec::new() }
    }

    fn clear(&mut self) {
        self.round += 1;
        self.list.clear();
    }

    /// Add `pc` and everything it reaches without reading a character.
    fn add(&mut self, prog: &[Inst], pc: usize, pos: usize, len: usize) {
        self.stack.push(pc);
        while let Some(pc) = self.stack.pop() {
            if self.on[pc] == self.round {
                continue;
            }
            self.on[pc] = self.round;
            match prog[pc] {
                Inst::Jmp(t) => self.stack.push(t),
                Inst::Split(a, b) => {
                    self.stack.push(b);
                    self.stack.push(a);
                }
                Inst::Start if pos == 0 => self.stack.push(pc + 1),
                Inst::End if pos == len => self.stack.push(pc + 1),
                Inst::Start | Inst::End => {}
                _ => self.list.push(pc),
            }
        }
    }
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn err(&self, message: &str) -> PatternError {
        PatternError { at: self.i.min(self.s.len().saturating_sub(1)), message: message.into() }
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn alt(&mut self) -> Result<Node, PatternError> {
        let mut options = vec![self.concat()?];
        while self.peek() == Some('|') {
            self.i += 1;
            options.push(self.concat()?);
        }
        Ok(if options.len() == 1 { options.pop().unwrap() } else { Node::Alt(options) })
    }

    fn concat(&mut self) -> Result<Node, PatternError> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            items.push(self.quantifier(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Concat(items),
        })
    }

    fn atom(&mut self) -> Result<Node, PatternError> {
        let c = self.peek().ok_or_else(|| self.err("the pattern ends too early"))?;
        self.i += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '(' => {
                if self.peek() == Some('?') {
                    if self.s.get(self.i + 1) == Some(&':') {
                        self.i += 2;
                    } else {
                        return Err(self.err("only (?: ) groups are supported, not look-around or named groups"));
                    }
                }
                let inner = self.alt()?;
                if self.peek() != Some(')') {
                    return Err(self.err("'(' without ')'"));
                }
                self.i += 1;
                inner
            }
            '[' => Node::Class(self.class()?),
            '\\' => self.escape(false)?,
            '*' | '+' | '?' | '{' => {
                self.i -= 1;
                return Err(self.err("a repeat ('*', '+', '?', '{') with nothing before it"));
            }
            c => Node::Char(c),
        })
    }

    /// After a backslash. In a class, `\d` and friends are ranges too.
    fn escape(&mut self, _in_class: bool) -> Result<Node, PatternError> {
        let c = self.peek().ok_or_else(|| self.err("'\\' at the end"))?;
        self.i += 1;
        let digit = vec![('0', '9')];
        let word = vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];
        let space = vec![(' ', ' '), ('\t', '\t'), ('\n', '\n'), ('\r', '\r'), ('\u{0B}', '\u{0C}')];
        let class = |ranges, negated| Node::Class(Class { ranges, negated });
        Ok(match c {
            'd' => class(digit, false),
            'D' => class(digit, true),
            'w' => class(word, false),
            'W' => class(word, true),
            's' => class(space, false),
            'S' => class(space, true),
            'n' => Node::Char('\n'),
            't' => Node::Char('\t'),
            'r' => Node::Char('\r'),
            c if c.is_ascii_punctuation() || c == ' ' => Node::Char(c),
            c if c.is_ascii_digit() => return Err(self.err("back references are not supported")),
            _ => return Err(self.err("unknown escape; escape only punctuation, or use \\d \\w \\s \\n \\t")),
        })
    }

    fn class(&mut self) -> Result<Class, PatternError> {
        let mut negated = false;
        if self.peek() == Some('^') {
            negated = true;
            self.i += 1;
        }
        let mut ranges = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or_else(|| self.err("'[' without ']'"))?;
            if c == ']' && !first {
                self.i += 1;
                break;
            }
            first = false;
            self.i += 1;
            let lo = match c {
                '\\' => match self.escape(true)? {
                    Node::Char(ch) => ch,
                    Node::Class(cl) if !cl.negated => {
                        ranges.extend(cl.ranges);
                        continue;
                    }
                    _ => return Err(self.err("\\D, \\W and \\S cannot be inside [ ]")),
                },
                c => c,
            };
            // a range a-z (a '-' at the end is itself)
            if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|&n| n != ']') {
                self.i += 1;
                let hi = match self.peek() {
                    Some('\\') => {
                        self.i += 1;
                        match self.escape(true)? {
                            Node::Char(ch) => ch,
                            _ => return Err(self.err("a range must end in one character")),
                        }
                    }
                    Some(h) => {
                        self.i += 1;
                        h
                    }
                    None => return Err(self.err("'[' without ']'")),
                };
                if hi < lo {
                    return Err(self.err("a range goes from low to high, like a-z"));
                }
                ranges.push((lo, hi));
            } else {
                ranges.push((lo, lo));
            }
        }
        Ok(Class { ranges, negated })
    }

    fn quantifier(&mut self, atom: Node) -> Result<Node, PatternError> {
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => {
                let start = self.i;
                self.i += 1;
                let num = |p: &mut Parser| -> Option<u32> {
                    let from = p.i;
                    while p.peek().is_some_and(|c| c.is_ascii_digit()) {
                        p.i += 1;
                    }
                    p.s[from..p.i].iter().collect::<String>().parse().ok()
                };
                let min = num(self).ok_or_else(|| self.err("'{' must hold a count, like {3} or {2,5}"))?;
                let max = if self.peek() == Some(',') {
                    self.i += 1;
                    num(self)
                } else {
                    Some(min)
                };
                if self.peek() != Some('}') {
                    self.i = start;
                    return Err(self.err("'{' must hold a count, like {3} or {2,5}"));
                }
                if max.is_some_and(|m| m < min) || min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
                    return Err(self.err("a count must be at most 1000, and {n,m} needs n <= m"));
                }
                (min, max)
            }
            _ => return Ok(atom),
        };
        self.i += 1;
        if self.peek() == Some('?') {
            self.i += 1; // lazy: the same for a whole match
        }
        if matches!(self.peek(), Some('*' | '+' | '{')) {
            return Err(self.err("two repeats in a row; use a group: (a+)*"));
        }
        if matches!(atom, Node::Start | Node::End) {
            return Err(self.err("'^' and '$' cannot repeat"));
        }
        Ok(Node::Repeat(Box::new(atom), min, max))
    }
}

struct Compiler {
    prog: Vec<Inst>,
    classes: Vec<Class>,
}

impl Compiler {
    fn push(&mut self, i: Inst) -> Result<usize, String> {
        if self.prog.len() >= MAX_PROGRAM {
            return Err("the pattern is too big".into());
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn emit(&mut self, n: &Node) -> Result<(), String> {
        match n {
            Node::Empty => {}
            Node::Char(c) => {
                self.push(Inst::Char(*c))?;
            }
            Node::Any => {
                self.push(Inst::Any)?;
            }
            Node::Class(c) => {
                self.classes.push(c.clone());
                self.push(Inst::Class(self.classes.len() - 1))?;
            }
            Node::Start => {
                self.push(Inst::Start)?;
            }
            Node::End => {
                self.push(Inst::End)?;
            }
            Node::Concat(items) => {
                for i in items {
                    self.emit(i)?;
                }
            }
            Node::Alt(options) => {
                // split to each option; every option jumps to the end
                let mut jumps = Vec::new();
                for (k, o) in options.iter().enumerate() {
                    if k + 1 < options.len() {
                        let split = self.push(Inst::Split(0, 0))?;
                        self.emit(o)?;
                        jumps.push(self.push(Inst::Jmp(0))?);
                        let next = self.prog.len();
                        self.prog[split] = Inst::Split(split + 1, next);
                    } else {
                        self.emit(o)?;
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat(body, min, max) => {
                for _ in 0..*min {
                    self.emit(body)?;
                }
                match max {
                    None => {
                        let split = self.push(Inst::Split(0, 0))?;
                        self.emit(body)?;
                        self.push(Inst::Jmp(split))?;
                        let end = self.prog.len();
                        self.prog[split] = Inst::Split(split + 1, end);
                    }
                    Some(max) => {
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.push(Inst::Split(0, 0))?);
                            self.emit(body)?;
                        }
                        let end = self.prog.len();
                        for s in splits {
                            self.prog[s] = Inst::Split(s + 1, end);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, t: &str) -> bool {
        Pattern::new(p).unwrap_or_else(|e| panic!("{p}: {e}")).matches(t)
    }

    #[test]
    fn matches_whole_text() {
        assert!(m("abc", "abc") && !m("abc", "abcd") && !m("abc", "xabc"));
        assert!(m("a.c", "abc") && !m("a.c", "a\nc"));
        assert!(m("[a-c]+", "abcabc") && !m("[a-c]+", "abd"));
        assert!(m("[^0-9]*", "abc") && !m("[^0-9]*", "a1"));
        assert!(m(r"\d{5}", "12345") && !m(r"\d{5}", "1234") && !m(r"\d{5}", "123456"));
        assert!(m(r"\d{2,4}", "123") && !m(r"\d{2,4}", "12345"));
        assert!(m(r"a{2,}", "aaaa") && !m(r"a{2,}", "a"));
        assert!(m("colou?r", "color") && m("colou?r", "colour"));
        assert!(m("cat|dog", "dog") && !m("cat|dog", "cow"));
        assert!(m("(ab)+", "ababab") && !m("(ab)+", "aba"));
        assert!(m("(?:ab|cd)*e", "abcde") && m("(?:ab|cd)*e", "e"));
        assert!(m(r"\w+@\w+\.\w+", "me@example.com") && !m(r"\w+@\w+\.\w+", "me@example"));
        assert!(m(r"[\w.-]+", "a.b-c_d"));
        assert!(m(r"\s*x\s*", "  x ") && m(r"\S+", "abc") && !m(r"\S+", "a c"));
        assert!(m("^abc$", "abc") && m("a|^b", "b"));
        assert!(m("", "") && !m("", "a"));
        assert!(m("[a-]+", "a-a") && m("[]a]+", "]a"));
        assert!(m("ü+ß", "üüß"));
        assert!(m(r"\(\d\)", "(1)"));
        assert!(m("a*?b", "aab"));
        // a postal code like 12345 or 12345-6789
        assert!(m(r"\d{5}(-\d{4})?", "12345-6789") && !m(r"\d{5}(-\d{4})?", "12345-67"));
    }

    #[test]
    fn errors_say_where() {
        for (p, at) in [("(ab", 2), ("ab)", 2), ("[a-", 2), ("*a", 0), ("a{x}", 2), ("a{3,2}", 5), (r"\1", 1), ("(?=a)", 1), ("a**", 2), ("[z-a]", 4), (r"\q", 1), ("a{1001}", 6)] {
            match Pattern::new(p) {
                Ok(_) => panic!("{p} compiled"),
                Err(e) => assert_eq!(e.at, at, "{p}: {e}"),
            }
        }
        assert!(Pattern::new("(a{1000}){1000}").is_err(), "too big");
    }

    #[test]
    fn no_slow_patterns() {
        // the classic catastrophic pattern: linear here
        let p = Pattern::new("(a+)+$").unwrap();
        let text = "a".repeat(10_000) + "b";
        let t = crate::time::Instant::now();
        assert!(!p.matches(&text));
        assert!(t.elapsed().as_millis() < 500);
        let p = Pattern::new("(a|a)*(a|a)*(a|a)*c").unwrap();
        assert!(!p.matches(&"a".repeat(5000)));
    }
}
