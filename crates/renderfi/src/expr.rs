//! Small expressions in markup: `{count * 2}`, `{done ? "task done" : "task"}`.
//!
//! The language is a strict subset of JavaScript: an expression that is
//! valid here means the same in JavaScript (with the built-in functions
//! below as plain functions). It has values, paths of signals, operators,
//! `a ? b : c` and calls of a small, fixed set of functions. It has no
//! loops, no user functions and no access to nodes, files or the network,
//! so it is safe in documents that are not trusted.
//!
//! An expression is parsed once into a flat list of steps for a small
//! stack machine. It lists the signal paths it reads (`names`), so the
//! signal table knows its dependencies without running it.

use crate::Value;
use std::sync::Arc;

/// Most steps of one expression. A longer one does not load.
pub const MAX_STEPS: usize = 256;
/// Most bytes of a text an expression makes. A longer one is null.
pub const MAX_TEXT: usize = 64 * 1024;
/// Deepest nesting of brackets and operators.
const MAX_DEPTH: u32 = 32;

/// The functions of the language. The set is fixed.
pub const FUNCTIONS: &[(&str, &str)] = &[
    ("len", "len(x): the number of rows of a list, or of characters of a text"),
    ("count", "count(list, \"field\"): the rows whose field is true"),
    ("sum", "sum(list, \"field\"): the sum of a field over the rows"),
    ("min", "min(a, b, ...) or min(list, \"field\"): the smallest number"),
    ("max", "max(a, b, ...) or max(list, \"field\"): the largest number"),
    ("any", "any(list, \"field\"): true when the field is true in a row"),
    ("all", "all(list, \"field\"): true when the field is true in every row"),
    ("abs", "abs(x)"),
    ("round", "round(x): the nearest whole number"),
    ("floor", "floor(x)"),
    ("ceil", "ceil(x)"),
    ("clamp", "clamp(x, low, high)"),
    ("fixed", "fixed(x, digits): a number as text with that many decimals"),
    ("upper", "upper(text)"),
    ("lower", "lower(text)"),
    ("trim", "trim(text)"),
    ("String", "String(x): any value as text, as JavaScript does it: true, false and null give \"true\", \"false\" and \"null\""),
    ("contains", "contains(text, part)"),
    ("plural", "plural(n) or plural(n, {type: \"ordinal\"}): the plural form of n (\"one\", \"few\", \"other\"...) in the locale; plural(n, {one: \"# item\", other: \"# items\"}): the text of that form (# is n); plural(n, \"item\", \"items\"): the first text when n is 1"),
    ("formatNumber", "formatNumber(x, {style: \"currency\", currency: \"EUR\"}): x as Intl.NumberFormat writes it in env.locale (the options are optional)"),
    ("formatDate", "formatDate(d, {dateStyle: \"medium\"}): a time (ms since 1970, or ISO text) as Intl.DateTimeFormat writes it"),
    ("formatDateRange", "formatDateRange(a, b, {dateStyle: \"medium\"}): two times as one range (formatRange)"),
    ("relativeTime", "relativeTime(-3, \"day\", {numeric: \"auto\"}): \"3 days ago\" (Intl.RelativeTimeFormat)"),
    ("formatList", "formatList(list, \"field\", {type: \"disjunction\"}): a field of the rows as \"a, b, and c\" (Intl.ListFormat)"),
];

/// The functions of Intl. Each takes an options object as its last
/// value, and reads the locale from `env.locale` (or `locale` of the options).
#[derive(Clone, Copy, Debug, PartialEq)]
enum IntlFunc {
    Number,
    Date,
    DateRange,
    Relative,
    List,
    Plural,
}

impl IntlFunc {
    fn of(name: &str) -> Option<(IntlFunc, u8, u8)> {
        Some(match name {
            "formatNumber" => (IntlFunc::Number, 1, 1),
            "formatDate" => (IntlFunc::Date, 1, 1),
            "formatDateRange" => (IntlFunc::DateRange, 2, 2),
            "relativeTime" => (IntlFunc::Relative, 2, 2),
            "formatList" => (IntlFunc::List, 1, 1),
            "plural" => (IntlFunc::Plural, 1, 1),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Func {
    Len,
    Min,
    Max,
    Abs,
    Round,
    Floor,
    Ceil,
    Clamp,
    Fixed,
    Upper,
    Lower,
    Trim,
    Text,
    Contains,
    Plural,
}

/// What a list function does with a field of the rows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Agg {
    /// The field of each row, joined by U+001F (for formatList).
    Items,
    Count,
    Sum,
    Min,
    Max,
    Any,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Const(u16),
    /// The value of the signal `names[i]`.
    Name(u16),
    /// The length of the list or the text `names[i]`.
    Len(u16),
    Neg,
    Not,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    /// `&&`: a falsy top stays and the jump is taken; else it is dropped.
    AndJump(u16),
    /// `||`: a truthy top stays and the jump is taken; else it is dropped.
    OrJump(u16),
    /// `??`: a top that is not null stays and the jump is taken.
    NullJump(u16),
    /// `?:`: take the top; jump when it is falsy.
    JumpFalse(u16),
    Jump(u16),
    Call(Func, u8),
    /// A list function: (what, the list `names[i]`, the field `consts[i]`).
    Rows(Agg, u16, u16),
    /// `[a, b, c]`: the truthy items as texts, joined with a space.
    Classes(u8),
    /// A function of Intl: (which, values before the options, options, the
    /// option names `consts[i]` joined by newlines). The locale is on top.
    Intl(IntlFunc, u8, u8, u16),
    /// A piece of a text with bindings: null, true and false are no text.
    Piece,
    /// Join the top `n` texts.
    Concat(u16),
}

/// A parsed expression.
#[derive(Debug, PartialEq)]
pub struct Expr {
    /// The text it was made from.
    pub source: Box<str>,
    ops: Box<[Op]>,
    consts: Box<[Value]>,
    /// The signal paths it reads, each once.
    pub names: Box<[Box<str>]>,
    /// `path = value`: the path that is written (a handler).
    pub assign: Option<Box<str>>,
}

/// Why an expression does not parse: the column (1-based) and the reason.
#[derive(Clone, Debug, PartialEq)]
pub struct ExprError {
    pub col: usize,
    pub message: String,
}

impl std::fmt::Display for ExprError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at character {})", self.message, self.col)
    }
}

/// What an expression reads while it runs. The signal table gives it.
pub trait Scope {
    /// The value of `names[i]`. Null: no value.
    fn get(&mut self, name: usize) -> Value;
    /// The number of rows of the list `names[i]`. None: not a list.
    fn rows(&mut self, name: usize) -> Option<usize>;
    /// Call `f` with the field `field` of each row of the list `names[i]`.
    fn each(&mut self, name: usize, field: &str, f: &mut dyn FnMut(&Value));
}

// ---- values ------------------------------------------------------------------

/// JavaScript's "truthy": all but false, 0, NaN, "" and null.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0 && !f.is_nan(),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// A value as a number, the way JavaScript's operators see it.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(*b as u8 as f64),
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() { Some(0.0) } else { s.parse().ok() }
        }
        _ => None,
    }
}

/// A number as text, as JavaScript's `String(n)` prints it: `3`, `0.5`,
/// `-0` is `0`, `NaN`, `Infinity`, `1e-7`, `1e+21`.
pub fn number_text(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f < 0.0 { "-Infinity" } else { "Infinity" }.into();
    }
    if f == 0.0 {
        return "0".into();
    }
    if f.fract() == 0.0 && f.abs() < 1e15 {
        return format!("{}", f as i64);
    }
    // the shortest digits that read back as f, and the exponent: d.ddd e x
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let n = exp.parse::<i32>().unwrap_or(0) + 1; // the point is after n digits
    let k = digits.len() as i32;
    let mut out = String::new();
    if f < 0.0 {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n - 1 < 0 { '-' } else { '+' });
        out.push_str(&(n - 1).abs().to_string());
    }
    out
}

/// A value as text, the way JavaScript's `String(x)` does it.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => number_text(*f),
        Value::String(s) => s.to_string(),
        Value::Color(c) => {
            let [a, r, g, b] = c.to_be_bytes();
            if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
        }
        Value::Length(l) => format!("{l:?}"),
        other => format!("{other:?}"),
    }
}

/// A whole number stays an integer; else a float.
fn num(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 { Value::Int(f as i64) } else { Value::Float(f) }
}

fn is_number(v: &Value) -> bool {
    matches!(v, Value::Int(_) | Value::Float(_))
}

/// `==` of JavaScript for the values there are here.
fn loose_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_), Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_)) => match (number(a), number(b)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
        _ => a == b,
    }
}

/// `===` of JavaScript: no conversion (all numbers are one type).
fn strict_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (x, y) if is_number(x) && is_number(y) => number(x) == number(y),
        _ => a == b,
    }
}

// ---- the parser ----------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Path(String),
    /// An operator or a bracket.
    P(&'static str),
    End,
}

const PUNCT: &[&str] = &["===", "!==", "==", "!=", "<=", ">=", "&&", "||", "??", "+", "-", "*", "/", "%", "<", ">", "!", "?", ":", "(", ")", "[", "]", "{", "}", ",", "=", "."];

struct Parser<'a> {
    src: &'a str,
    i: usize,
    tok: Tok,
    /// Where `tok` starts.
    at: usize,
    ops: Vec<Op>,
    consts: Vec<Value>,
    names: Vec<Box<str>>,
    depth: u32,
    /// Where the names are in `src`, when asked for ([`name_spans`]).
    spans: Option<Vec<NameSpan>>,
}

/// Where a name (the path of a signal) is in the text of an expression.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NameSpan {
    /// The first byte and the number of bytes.
    pub at: usize,
    pub len: usize,
    /// The place takes a path only: a list (`len(rows)`, `rows.length`,
    /// `count(rows, "f")`) or the target of a handler.
    pub path_only: bool,
}

/// The names of an expression, in the order of the text. `handler`:
/// `path = value` is allowed.
pub fn name_spans(src: &str, handler: bool) -> Result<Vec<NameSpan>, ExprError> {
    let mut spans = Some(Vec::new());
    Expr::parse_with(src, handler, &mut spans)?;
    let mut spans = spans.unwrap_or_default();
    rf_util::sort::sort_by_key(&mut spans, |s| s.at);
    Ok(spans)
}

type Res<T> = Result<T, ExprError>;

impl<'a> Parser<'a> {
    fn err<T>(&self, message: impl Into<String>) -> Res<T> {
        Err(ExprError { col: self.at + 1, message: message.into() })
    }

    fn next(&mut self) -> Res<()> {
        let b = self.src.as_bytes();
        while self.i < b.len() && b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
        self.at = self.i;
        let Some(&c) = b.get(self.i) else {
            self.tok = Tok::End;
            return Ok(());
        };
        if c.is_ascii_digit() || (c == b'.' && b.get(self.i + 1).is_some_and(u8::is_ascii_digit)) {
            let start = self.i;
            while self.i < b.len() && (b[self.i].is_ascii_digit() || b[self.i] == b'.') {
                self.i += 1;
            }
            if self.i < b.len() && (b[self.i] == b'e' || b[self.i] == b'E') {
                self.i += 1;
                if self.i < b.len() && (b[self.i] == b'+' || b[self.i] == b'-') {
                    self.i += 1;
                }
                while self.i < b.len() && b[self.i].is_ascii_digit() {
                    self.i += 1;
                }
            }
            let text = &self.src[start..self.i];
            return match text.parse::<f64>() {
                Ok(f) if f.is_finite() => {
                    self.tok = Tok::Num(f);
                    Ok(())
                }
                _ => self.err(format!("'{text}' is not a number")),
            };
        }
        if c == b'"' || c == b'\'' {
            self.i += 1;
            let mut s = String::new();
            let mut chars = self.src[self.i..].char_indices();
            loop {
                let Some((k, ch)) = chars.next() else { return self.err(format!("the text that starts with {} does not end", c as char)) };
                if ch == c as char {
                    self.i += k + 1;
                    break;
                }
                if ch == '\\' {
                    match chars.next() {
                        Some((_, 'n')) => s.push('\n'),
                        Some((_, 't')) => s.push('\t'),
                        Some((_, e @ ('\\' | '"' | '\''))) => s.push(e),
                        _ => return self.err("in a text, only \\n, \\t, \\\\, \\\" and \\' are escapes"),
                    }
                } else {
                    s.push(ch);
                }
            }
            self.tok = Tok::Str(s);
            return Ok(());
        }
        let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
        if ident(c) {
            let start = self.i;
            loop {
                while self.i < b.len() && ident(b[self.i]) {
                    self.i += 1;
                }
                // a path: names joined by dots
                if self.i + 1 < b.len() && b[self.i] == b'.' && ident(b[self.i + 1]) {
                    self.i += 1;
                } else {
                    break;
                }
            }
            self.tok = Tok::Path(self.src[start..self.i].to_string());
            return Ok(());
        }
        for p in PUNCT {
            if self.src[self.i..].starts_with(p) {
                self.i += p.len();
                self.tok = Tok::P(p);
                return Ok(());
            }
        }
        let ch = self.src[self.i..].chars().next().unwrap_or(' ');
        let hint = match ch {
            '`' => "; write a text as \"...\" and join with +",
            '{' | '}' => "; objects and blocks are not part of the expression language",
            ';' => "; an expression is one value, not statements",
            _ => "",
        };
        self.err(format!("'{ch}' is not part of the expression language{hint}"))
    }

    fn eat(&mut self, p: &str) -> Res<bool> {
        if matches!(&self.tok, Tok::P(x) if *x == p) {
            self.next()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn expect(&mut self, p: &str) -> Res<()> {
        if self.eat(p)? { Ok(()) } else { self.err(format!("expected '{p}'")) }
    }

    fn push(&mut self, op: Op) -> Res<usize> {
        if self.ops.len() >= MAX_STEPS {
            return self.err(format!("the expression is too long (more than {MAX_STEPS} steps); compute the value in code"));
        }
        self.ops.push(op);
        Ok(self.ops.len() - 1)
    }

    fn constant(&mut self, v: Value) -> Res<u16> {
        let i = match self.consts.iter().position(|c| *c == v) {
            Some(i) => i,
            None => {
                self.consts.push(v);
                self.consts.len() - 1
            }
        };
        Ok(i as u16)
    }

    /// Note the name of `len` bytes at `at` ([`name_spans`]).
    fn span(&mut self, at: usize, len: usize, path_only: bool) {
        if let Some(s) = &mut self.spans {
            s.push(NameSpan { at, len, path_only });
        }
    }

    fn name(&mut self, path: &str) -> u16 {
        match self.names.iter().position(|n| &**n == path) {
            Some(i) => i as u16,
            None => {
                self.names.push(path.into());
                (self.names.len() - 1) as u16
            }
        }
    }

    /// Point the jump at `at` to the next step.
    fn land(&mut self, at: usize) {
        let to = self.ops.len() as u16;
        self.ops[at] = match self.ops[at] {
            Op::AndJump(_) => Op::AndJump(to),
            Op::OrJump(_) => Op::OrJump(to),
            Op::NullJump(_) => Op::NullJump(to),
            Op::JumpFalse(_) => Op::JumpFalse(to),
            _ => Op::Jump(to),
        };
    }

    fn deeper(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { self.err(format!("the expression nests more than {MAX_DEPTH} deep")) } else { Ok(()) }
    }

    fn ternary(&mut self) -> Res<()> {
        self.deeper()?;
        self.nullish()?;
        if self.eat("?")? {
            let to_else = self.push(Op::JumpFalse(0))?;
            self.ternary()?;
            let to_end = self.push(Op::Jump(0))?;
            self.land(to_else);
            self.expect(":")?;
            self.ternary()?;
            self.land(to_end);
        }
        self.depth -= 1;
        Ok(())
    }

    fn nullish(&mut self) -> Res<()> {
        let start = self.at;
        self.or()?;
        let mut used = false;
        while self.eat("??")? {
            used = true;
            let j = self.push(Op::NullJump(0))?;
            self.or()?;
            self.land(j);
        }
        // JavaScript does not allow `a ?? b || c` without brackets
        if used && self.top_level_logic(start) {
            self.at = start;
            return self.err("'??' cannot be mixed with '||' or '&&'; add brackets");
        }
        Ok(())
    }

    /// Does the source from `start` to the current token have `||` or
    /// `&&` outside brackets and texts?
    fn top_level_logic(&self, start: usize) -> bool {
        let (mut depth, mut quote) = (0i32, None);
        let b = &self.src.as_bytes()[start..self.at.max(start)];
        for (i, &c) in b.iter().enumerate() {
            match (quote, c) {
                (Some(q), c) if c == q && b.get(i.wrapping_sub(1)) != Some(&b'\\') => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(c),
                (None, b'(' | b'[') => depth += 1,
                (None, b')' | b']') => depth -= 1,
                (None, b'|' | b'&') if depth == 0 && b.get(i + 1) == Some(&c) => return true,
                _ => {}
            }
        }
        false
    }

    fn or(&mut self) -> Res<()> {
        self.and()?;
        while self.eat("||")? {
            let j = self.push(Op::OrJump(0))?;
            self.and()?;
            self.land(j);
        }
        Ok(())
    }

    fn and(&mut self) -> Res<()> {
        self.equality()?;
        while self.eat("&&")? {
            let j = self.push(Op::AndJump(0))?;
            self.equality()?;
            self.land(j);
        }
        Ok(())
    }

    fn binary(&mut self, table: &[(&str, Op)], next: fn(&mut Self) -> Res<()>) -> Res<()> {
        next(self)?;
        'more: loop {
            for (p, op) in table {
                if self.eat(p)? {
                    next(self)?;
                    self.push(*op)?;
                    continue 'more;
                }
            }
            return Ok(());
        }
    }

    fn equality(&mut self) -> Res<()> {
        self.binary(&[("===", Op::StrictEq), ("!==", Op::StrictNe), ("==", Op::Eq), ("!=", Op::Ne)], Self::relational)
    }

    fn relational(&mut self) -> Res<()> {
        self.binary(&[("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)], Self::additive)
    }

    fn additive(&mut self) -> Res<()> {
        self.binary(&[("+", Op::Add), ("-", Op::Sub)], Self::multiplicative)
    }

    fn multiplicative(&mut self) -> Res<()> {
        self.binary(&[("*", Op::Mul), ("/", Op::Div), ("%", Op::Rem)], Self::unary)
    }

    fn unary(&mut self) -> Res<()> {
        self.deeper()?;
        if self.eat("!")? {
            self.unary()?;
            self.push(Op::Not)?;
        } else if self.eat("-")? {
            self.unary()?;
            self.push(Op::Neg)?;
        } else if self.eat("+")? {
            // (a number: `+x`)
            self.unary()?;
            self.push(Op::Neg)?;
            self.push(Op::Neg)?;
        } else {
            self.primary()?;
        }
        self.depth -= 1;
        Ok(())
    }

    fn primary(&mut self) -> Res<()> {
        match std::mem::replace(&mut self.tok, Tok::End) {
            Tok::Num(f) => {
                self.next()?;
                let c = self.constant(num(f))?;
                self.push(Op::Const(c))?;
            }
            Tok::Str(s) => {
                self.next()?;
                let c = self.constant(Value::from(s))?;
                self.push(Op::Const(c))?;
            }
            Tok::Path(p) => {
                let at = self.at;
                self.next()?;
                if self.tok == Tok::P("(") {
                    self.at = at;
                    return self.call(&p);
                }
                let c = match p.as_str() {
                    "true" => Some(Value::Bool(true)),
                    "false" => Some(Value::Bool(false)),
                    "null" => Some(Value::Null),
                    _ => None,
                };
                if let Some(v) = c {
                    let c = self.constant(v)?;
                    self.push(Op::Const(c))?;
                } else if p.as_bytes()[0].is_ascii_digit() {
                    self.at = at;
                    return self.err(format!("'{p}' is not a name: a name starts with a letter"));
                } else if matches!(p.as_str(), "undefined" | "this" | "new" | "typeof" | "function" | "var" | "let" | "const" | "if" | "for" | "while" | "return" | "in" | "of" | "delete" | "void" | "await") {
                    self.at = at;
                    return self.err(format!("'{p}' is not part of the expression language (use null for no value)"));
                } else if let Some(list) = p.strip_suffix(".length") {
                    self.span(at, list.len(), true);
                    let n = self.name(list);
                    self.push(Op::Len(n))?;
                } else {
                    self.span(at, p.len(), false);
                    let n = self.name(&p);
                    self.push(Op::Name(n))?;
                }
            }
            Tok::P("(") => {
                self.next()?;
                self.ternary()?;
                self.expect(")")?;
            }
            Tok::P("[") => {
                self.next()?;
                let mut n = 0u32;
                while self.tok != Tok::P("]") {
                    self.ternary()?;
                    n += 1;
                    if !self.eat(",")? {
                        break;
                    }
                }
                self.expect("]")?;
                if n > 64 {
                    return self.err("a class list has at most 64 items");
                }
                self.push(Op::Classes(n as u8))?;
            }
            Tok::End => return self.err("the expression ends too early"),
            Tok::P("=") => return self.err("'=' writes a value: it is only allowed as `path = value` in a handler like on-click={open = !open}; to compare use =="),
            Tok::P("{" | "}") => return self.err("'{' is not part of the expression language: objects are only the options of formatNumber, formatDate, formatDateRange, relativeTime, formatList and plural"),
            Tok::P(p) => return self.err(format!("unexpected '{p}'")),
        }
        Ok(())
    }

    /// `formatNumber(x, {style: "percent"})`: the values, the options object, the locale.
    fn intl_call(&mut self, name: &str, func: IntlFunc, min: u8, extra: u8) -> Res<()> {
        let func_at = self.at;
        self.expect("(")?;
        let mut n: u8 = 0;
        let mut keys: Vec<String> = Vec::new();
        // formatList(list, "field"): the field of the rows
        if func == IntlFunc::List {
            let Tok::Path(list) = self.tok.clone() else {
                self.at = func_at;
                return self.err("formatList takes a list and the name of a field: formatList(people, \"name\")");
            };
            let list_at = self.at;
            self.next()?;
            self.span(list_at, list.len(), true);
            self.expect(",")?;
            let Tok::Str(field) = self.tok.clone() else {
                self.at = func_at;
                return self.err("formatList takes a list and the name of a field: formatList(people, \"name\")");
            };
            self.next()?;
            let l = self.name(&list);
            let c = self.constant(Value::from(field))?;
            self.push(Op::Rows(Agg::Items, l, c))?;
            n = 1;
            if !self.eat(",")? {
                self.expect(")")?;
                return self.intl_end(func, n, &keys);
            }
        }
        while self.tok != Tok::P(")") {
            if self.tok == Tok::P("{") {
                self.next()?;
                while self.tok != Tok::P("}") {
                    let key = match std::mem::replace(&mut self.tok, Tok::End) {
                        Tok::Path(k) if !k.contains('.') => k,
                        Tok::Str(k) => k,
                        _ => return self.err("an option is name: value, like {style: \"percent\"}"),
                    };
                    self.next()?;
                    self.expect(":")?;
                    self.ternary()?;
                    if keys.len() >= 32 {
                        return self.err("at most 32 options");
                    }
                    keys.push(key);
                    if !self.eat(",")? {
                        break;
                    }
                }
                self.expect("}")?;
                self.eat(",")?;
                if self.tok != Tok::P(")") {
                    return self.err("the options {...} are the last value of the call");
                }
                break;
            }
            self.ternary()?;
            n += 1;
            if !self.eat(",")? {
                break;
            }
        }
        self.expect(")")?;
        // plural(n, "item", "items"): the old form
        if func == IntlFunc::Plural && n == 3 && keys.is_empty() {
            self.push(Op::Call(Func::Plural, 3))?;
            return Ok(());
        }
        if n < min || n > min + extra {
            self.at = func_at;
            let usage = FUNCTIONS.iter().find(|f| f.0 == name).map_or("", |f| f.1);
            return self.err(format!("{name} got {n} values; use it as {usage}"));
        }
        self.intl_end(func, n, &keys)
    }

    fn intl_end(&mut self, func: IntlFunc, n: u8, keys: &[String]) -> Res<()> {
        let k = self.constant(Value::from(keys.join("\n")))?;
        let locale = self.name("env.locale");
        self.push(Op::Name(locale))?;
        self.push(Op::Intl(func, n, keys.len() as u8, k))?;
        Ok(())
    }

    fn call(&mut self, name: &str) -> Res<()> {
        if let Some((func, min, _)) = IntlFunc::of(name) {
            // plural also takes two texts after n
            let extra = if func == IntlFunc::Plural { 2 } else { 0 };
            return self.intl_call(name, func, min, extra);
        }
        let func_at = self.at;
        self.expect("(")?;
        // list functions take a path and the name of a field
        let agg = match name {
            "count" => Some(Agg::Count),
            "sum" => Some(Agg::Sum),
            "any" => Some(Agg::Any),
            "all" => Some(Agg::All),
            "min" => Some(Agg::Min),
            "max" => Some(Agg::Max),
            _ => None,
        };
        if let (Some(agg), Tok::Path(list)) = (agg, self.tok.clone()) {
            let save = (self.i, self.at, self.tok.clone());
            self.next()?;
            if self.eat(",")?
                && let Tok::Str(field) = self.tok.clone()
            {
                self.next()?;
                if self.tok == Tok::P(")") {
                    self.next()?;
                    self.span(save.1, list.len(), true);
                    let n = self.name(&list);
                    let c = self.constant(Value::from(field))?;
                    self.push(Op::Rows(agg, n, c))?;
                    return Ok(());
                }
            }
            (self.i, self.at, self.tok) = save;
        }
        if matches!(name, "count" | "sum" | "any" | "all") {
            self.at = func_at;
            return self.err(format!("{name} takes a list and the name of a field: {name}(todos, \"done\")"));
        }
        if name == "len"
            && let Tok::Path(list) = self.tok.clone()
        {
            let save = (self.i, self.at, self.tok.clone());
            self.next()?;
            if self.tok == Tok::P(")") {
                self.next()?;
                self.span(save.1, list.len(), true);
                let n = self.name(&list);
                self.push(Op::Len(n))?;
                return Ok(());
            }
            (self.i, self.at, self.tok) = save;
        }
        let (func, min, max) = match name {
            "len" => (Func::Len, 1, 1),
            "min" => (Func::Min, 1, 16),
            "max" => (Func::Max, 1, 16),
            "abs" => (Func::Abs, 1, 1),
            "round" => (Func::Round, 1, 1),
            "floor" => (Func::Floor, 1, 1),
            "ceil" => (Func::Ceil, 1, 1),
            "clamp" => (Func::Clamp, 3, 3),
            "fixed" => (Func::Fixed, 2, 2),
            "upper" => (Func::Upper, 1, 1),
            "lower" => (Func::Lower, 1, 1),
            "trim" => (Func::Trim, 1, 1),
            "String" => (Func::Text, 1, 1),
            "contains" => (Func::Contains, 2, 2),
            _ => {
                self.at = func_at;
                let names = FUNCTIONS.iter().map(|f| f.0);
                let all: Vec<&str> = names.clone().collect();
                return self.err(format!("there is no function '{name}'{}; the functions are: {}", rf_util::suggest::hint(name, names), all.join(", ")));
            }
        };
        let mut n = 0;
        while self.tok != Tok::P(")") {
            self.ternary()?;
            n += 1;
            if !self.eat(",")? {
                break;
            }
        }
        self.expect(")")?;
        if n < min || n > max {
            self.at = func_at;
            let usage = FUNCTIONS.iter().find(|f| f.0 == name).map_or("", |f| f.1);
            return self.err(format!("{name} got {n} values; use it as {usage}"));
        }
        self.push(Op::Call(func, n as u8))?;
        Ok(())
    }
}

/// Does `src` start with `path =` (and not `==`): the form of a handler
/// that writes a signal.
pub fn is_assignment(src: &str) -> bool {
    let s = src.trim_start();
    let name = s.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '.');
    name.len() < s.len() && name.trim_start().strip_prefix('=').is_some_and(|rest| !rest.starts_with('='))
}

/// A piece of a text with bindings: `Hello {name}` is a text and an expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Part<'a> {
    Text(&'a str),
    Expr(&'a str),
}

impl Expr {
    /// Does it give true or false from a comparison (`a == b`, `a !== b`,
    /// `a < b`)? `on-click={open == true}` is then a mistake for `=`.
    pub fn compares(&self) -> bool {
        matches!(self.ops.last(), Some(Op::Eq | Op::Ne | Op::StrictEq | Op::StrictNe | Op::Lt | Op::Le | Op::Gt | Op::Ge))
    }

    /// Parse one expression. `handler`: `path = value` is allowed.
    pub fn parse(src: &str, handler: bool) -> Result<Expr, ExprError> {
        Expr::parse_with(src, handler, &mut None)
    }

    /// [`Expr::parse`]; `spans`: Some to get the places of the names.
    fn parse_with(src: &str, handler: bool, spans: &mut Option<Vec<NameSpan>>) -> Result<Expr, ExprError> {
        let mut p = Parser { src, i: 0, tok: Tok::End, at: 0, ops: Vec::new(), consts: Vec::new(), names: Vec::new(), depth: 0, spans: spans.take() };
        p.next()?;
        let mut assign = None;
        // `path = value`: one name, then one '=' (not '==')
        if let Tok::Path(target) = p.tok.clone() {
            let save = (p.i, p.at, p.tok.clone());
            p.next()?;
            if p.tok == Tok::P("=") {
                if !handler {
                    return p.err("'=' writes a value: it is only allowed in a handler like on-click={open = !open}; to compare use ==");
                }
                if matches!(target.as_str(), "true" | "false" | "null") || target.ends_with(".length") {
                    p.at = save.1;
                    return p.err(format!("'{target}' cannot be written"));
                }
                p.next()?;
                p.span(save.1, target.len(), true);
                assign = Some(target.into_boxed_str());
            } else {
                (p.i, p.at, p.tok) = save;
            }
        }
        p.ternary()?;
        if p.tok != Tok::End {
            let what = match &p.tok {
                Tok::P(",") => "an expression is one value; ',' is only allowed in calls and in [..]".to_string(),
                Tok::P(x) => format!("unexpected '{x}'"),
                _ => "two values with no operator between them".to_string(),
            };
            return p.err(what);
        }
        if handler && assign.is_none() {
            p.at = 0;
            return p.err("a handler in braces is one assignment, like {open = !open}; for other work name an action: on-click=\"save\"");
        }
        *spans = p.spans.take();
        Ok(Expr { source: src.into(), ops: p.ops.into(), consts: p.consts.into(), names: p.names.into(), assign })
    }

    /// Parse a text with bindings: the pieces are joined to one text.
    /// Null, true and false show as nothing (as in JSX).
    pub fn template(source: &str, parts: &[Part]) -> Result<Expr, ExprError> {
        let (mut ops, mut consts, mut names): (Vec<Op>, Vec<Value>, Vec<Box<str>>) = (Vec::new(), Vec::new(), Vec::new());
        for part in parts {
            match part {
                Part::Text(t) => {
                    // (a brace written as `&#123;` is a brace again)
                    consts.push(Value::from(&*rf_markup::plain_text(t)));
                    ops.push(Op::Const((consts.len() - 1) as u16));
                }
                Part::Expr(src) => {
                    if src.trim().is_empty() {
                        return Err(ExprError { col: 1, message: "empty braces in a text: put an expression between them, or write &#123;&#125; for braces as text".into() });
                    }
                    let e = Expr::parse(src, false)?;
                    // move the piece's steps behind what is there
                    let (base, cbase) = (ops.len() as u16, consts.len() as u16);
                    let map: Vec<u16> = e
                        .names
                        .iter()
                        .map(|n| match names.iter().position(|x| x == n) {
                            Some(i) => i as u16,
                            None => {
                                names.push(n.clone());
                                (names.len() - 1) as u16
                            }
                        })
                        .collect();
                    consts.extend(e.consts.iter().cloned());
                    for op in e.ops.iter() {
                        ops.push(match *op {
                            Op::Const(c) => Op::Const(c + cbase),
                            Op::Name(n) => Op::Name(map[n as usize]),
                            Op::Len(n) => Op::Len(map[n as usize]),
                            Op::Rows(a, n, c) => Op::Rows(a, map[n as usize], c + cbase),
                            Op::Intl(f, n, k, c) => Op::Intl(f, n, k, c + cbase),
                            Op::AndJump(t) => Op::AndJump(t + base),
                            Op::OrJump(t) => Op::OrJump(t + base),
                            Op::NullJump(t) => Op::NullJump(t + base),
                            Op::JumpFalse(t) => Op::JumpFalse(t + base),
                            Op::Jump(t) => Op::Jump(t + base),
                            other => other,
                        });
                    }
                    ops.push(Op::Piece);
                }
            }
            if ops.len() + 1 > MAX_STEPS {
                return Err(ExprError { col: 1, message: format!("the text has too many bindings (more than {MAX_STEPS} steps)") });
            }
        }
        ops.push(Op::Concat(parts.len() as u16));
        Ok(Expr { source: source.into(), ops: ops.into(), consts: consts.into(), names: names.into(), assign: None })
    }

    /// Is this only the value of one signal (`{user.name}`)? Then a
    /// binding needs no evaluator.
    pub fn plain_path(&self) -> Option<&str> {
        match (&*self.ops, self.assign.is_some()) {
            ([Op::Name(0)], false) => Some(&self.names[0]),
            _ => None,
        }
    }

    /// The names whose rows (not only their value) the expression reads.
    pub fn reads_rows(&self, name: usize) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::Len(n) | Op::Rows(_, n, _) if *n as usize == name))
    }

    /// Run the expression. The flag is true when a value had a wrong type
    /// (the result is null then).
    pub fn eval(&self, scope: &mut dyn Scope) -> (Value, bool) {
        let mut stack: Vec<Value> = Vec::with_capacity(8);
        let mut bad = false;
        let mut pc = 0;
        // (jumps only go forward, so the loop ends)
        while let Some(&op) = self.ops.get(pc) {
            pc += 1;
            match op {
                Op::Const(c) => stack.push(self.consts[c as usize].clone()),
                Op::Name(n) => stack.push(scope.get(n as usize)),
                Op::Len(n) => {
                    let v = match scope.rows(n as usize) {
                        Some(rows) => Value::Int(rows as i64),
                        None => match scope.get(n as usize) {
                            Value::String(s) => Value::Int(s.chars().count() as i64),
                            Value::Null => Value::Int(0),
                            _ => {
                                bad = true;
                                Value::Null
                            }
                        },
                    };
                    stack.push(v);
                }
                Op::Neg | Op::Not => {
                    let a = stack.pop().unwrap_or_default();
                    stack.push(if op == Op::Not {
                        Value::Bool(!truthy(&a))
                    } else {
                        match number(&a) {
                            Some(f) => num(-f),
                            None => {
                                bad = true;
                                Value::Null
                            }
                        }
                    });
                }
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem | Op::Eq | Op::Ne | Op::StrictEq | Op::StrictNe | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                    let b = stack.pop().unwrap_or_default();
                    let a = stack.pop().unwrap_or_default();
                    let v = binary(op, &a, &b);
                    bad |= v.is_none();
                    stack.push(v.unwrap_or_default());
                }
                Op::AndJump(to) | Op::OrJump(to) | Op::NullJump(to) => {
                    let top = stack.last().cloned().unwrap_or_default();
                    let stay = match op {
                        Op::AndJump(_) => !truthy(&top),
                        Op::OrJump(_) => truthy(&top),
                        _ => top != Value::Null,
                    };
                    if stay {
                        pc = to as usize;
                    } else {
                        stack.pop();
                    }
                }
                Op::JumpFalse(to) => {
                    if !truthy(&stack.pop().unwrap_or_default()) {
                        pc = to as usize;
                    }
                }
                Op::Jump(to) => pc = to as usize,
                Op::Call(f, n) => {
                    let at = stack.len().saturating_sub(n as usize);
                    let v = call(f, &stack[at..]);
                    stack.truncate(at);
                    bad |= v.is_none();
                    stack.push(v.unwrap_or_default());
                }
                Op::Rows(agg, n, c) => {
                    let field = self.consts[c as usize].as_str().unwrap_or("");
                    stack.push(rows(agg, n as usize, field, scope));
                }
                Op::Intl(f, n, nkeys, k) => {
                    let names = self.consts[k as usize].as_str().unwrap_or("");
                    let at = stack.len().saturating_sub(n as usize + nkeys as usize + 1);
                    let v = intl(f, &stack[at..], n as usize, names);
                    stack.truncate(at);
                    bad |= v.is_none();
                    stack.push(v.unwrap_or_default());
                }
                Op::Classes(n) => {
                    let at = stack.len().saturating_sub(n as usize);
                    let mut s = String::new();
                    // (as clsx does: a text, or a number that is not 0; true is dropped)
                    for v in stack[at..].iter().filter(|v| truthy(v) && !matches!(v, Value::Bool(_))) {
                        if !s.is_empty() {
                            s.push(' ');
                        }
                        s.push_str(&text(v));
                    }
                    stack.truncate(at);
                    bad |= s.len() > MAX_TEXT;
                    stack.push(if s.len() > MAX_TEXT { Value::Null } else { Value::from(s) });
                }
                Op::Piece => {
                    let v = stack.pop().unwrap_or_default();
                    stack.push(match v {
                        Value::Null | Value::Bool(_) => Value::from(""),
                        Value::String(_) => v,
                        other => Value::from(text(&other)),
                    });
                }
                Op::Concat(n) => {
                    let at = stack.len().saturating_sub(n as usize);
                    let mut s = String::new();
                    for v in &stack[at..] {
                        s.push_str(v.as_str().unwrap_or(""));
                    }
                    stack.truncate(at);
                    if s.len() > MAX_TEXT {
                        bad = true;
                        let mut end = MAX_TEXT;
                        while !s.is_char_boundary(end) {
                            end -= 1;
                        }
                        s.truncate(end);
                    }
                    stack.push(Value::from(s));
                }
            }
        }
        (stack.pop().unwrap_or_default(), bad)
    }
}

/// One operator with two values. None: a value of a wrong type.
fn binary(op: Op, a: &Value, b: &Value) -> Option<Value> {
    match op {
        Op::Add if matches!(a, Value::String(_)) || matches!(b, Value::String(_)) => {
            let s = text(a) + &text(b);
            (s.len() <= MAX_TEXT).then(|| Value::from(s))
        }
        Op::Add | Op::Sub | Op::Mul => {
            if let (Value::Int(x), Value::Int(y)) = (a, b) {
                let r = match op {
                    Op::Add => x.checked_add(*y),
                    Op::Sub => x.checked_sub(*y),
                    _ => x.checked_mul(*y),
                };
                if let Some(r) = r {
                    return Some(Value::Int(r));
                }
            }
            let (x, y) = (number(a)?, number(b)?);
            Some(num(match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                _ => x * y,
            }))
        }
        Op::Div | Op::Rem => {
            let (x, y) = (number(a)?, number(b)?);
            let r = if op == Op::Div { x / y } else { x % y };
            // (a division by zero has no number as its result: null, and
            // no warning, because signals with no value yet are 0)
            Some(if r.is_finite() { num(r) } else { Value::Null })
        }
        Op::Eq => Some(Value::Bool(loose_eq(a, b))),
        Op::Ne => Some(Value::Bool(!loose_eq(a, b))),
        Op::StrictEq => Some(Value::Bool(strict_eq(a, b))),
        Op::StrictNe => Some(Value::Bool(!strict_eq(a, b))),
        _ => {
            let ord = match (a, b) {
                (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
                _ => number(a)?.partial_cmp(&number(b)?),
            };
            use std::cmp::Ordering::*;
            Some(Value::Bool(match (op, ord) {
                (_, None) => false,
                (Op::Lt, Some(o)) => o == Less,
                (Op::Le, Some(o)) => o != Greater,
                (Op::Gt, Some(o)) => o == Greater,
                (_, Some(o)) => o != Less,
            }))
        }
    }
}

fn call(f: Func, args: &[Value]) -> Option<Value> {
    let n = |i: usize| number(args.get(i)?);
    let s = |i: usize| match args.get(i)? {
        Value::String(s) => Some(s.to_string()),
        Value::Null => Some(String::new()),
        v @ (Value::Int(_) | Value::Float(_) | Value::Bool(_)) => Some(text(v)),
        _ => None,
    };
    Some(match f {
        Func::Len => Value::Int(s(0)?.chars().count() as i64),
        Func::Min => num(args.iter().map(number).try_fold(f64::INFINITY, |m, x| x.map(|x| m.min(x)))?),
        Func::Max => num(args.iter().map(number).try_fold(f64::NEG_INFINITY, |m, x| x.map(|x| m.max(x)))?),
        Func::Abs => num(n(0)?.abs()),
        Func::Round => num((n(0)? + 0.5).floor()),
        Func::Floor => num(n(0)?.floor()),
        Func::Ceil => num(n(0)?.ceil()),
        Func::Clamp => num(n(0)?.max(n(1)?).min(n(2)?)),
        Func::Fixed => Value::from(format!("{:.*}", (n(1)?.max(0.0) as usize).min(20), n(0)?)),
        Func::Upper => Value::from(s(0)?.to_uppercase()),
        Func::Lower => Value::from(s(0)?.to_lowercase()),
        Func::Trim => Value::from(s(0)?.trim()),
        Func::Text => Value::from(text(args.first()?)),
        Func::Contains => Value::Bool(s(0)?.contains(&s(1)?)),
        Func::Plural => {
            if n(0)? == 1.0 {
                args[1].clone()
            } else {
                args[2].clone()
            }
        }
    })
}

/// One function of Intl: `args` are the values, then the option values,
/// then the locale (`env.locale`). None: a value or an option that does not work.
fn intl(f: IntlFunc, args: &[Value], n: usize, names: &str) -> Option<Value> {
    let locale = args.last().and_then(Value::as_str).unwrap_or("");
    let opt_values = &args[n..args.len().saturating_sub(1)];
    let names: Vec<&str> = if names.is_empty() { Vec::new() } else { names.split('\n').collect() };
    // a value that is not there yet (data still loading) shows nothing, with no warning
    if args.first().is_none_or(|v| *v == Value::Null) && n > 0 {
        return Some(Value::Null);
    }
    intl_impl(f, &args[..n], &names, opt_values, locale)
}

#[cfg(feature = "intl")]
fn intl_impl(f: IntlFunc, vals: &[Value], names: &[&str], opt_values: &[Value], locale: &str) -> Option<Value> {
    use rf_intl::{OptValue, Options};
    let mut o = Options::new();
    for (k, v) in names.iter().zip(opt_values) {
        match v {
            Value::Null => {}
            Value::Bool(b) => o.set(k, *b),
            Value::Int(_) | Value::Float(_) => o.set(k, number(v)?),
            other => o.set(k, OptValue::Str(text(other))),
        }
    }
    let tag = o.str("locale").filter(|s| !s.is_empty()).unwrap_or_else(|| if locale.is_empty() { "en".into() } else { locale.to_string() });
    let l = rf_intl::Locale::new(&tag);
    let time = |v: &Value| -> Option<f64> {
        match v {
            Value::String(s) => rf_intl::parse_iso(s, &rf_intl::TimeZone::local()),
            other => number(other),
        }
    };
    Some(Value::from(match f {
        IntlFunc::Number => l.format_number(number(vals.first()?)?, &rf_intl::NumberOptions::from_options(&o).ok()?),
        IntlFunc::Date => l.format_date(time(vals.first()?)?, &rf_intl::DateOptions::from_options(&o).ok()?),
        IntlFunc::DateRange => l.format_date_range(time(vals.first()?)?, time(vals.get(1)?)?, &rf_intl::DateOptions::from_options(&o).ok()?),
        IntlFunc::Relative => {
            let unit = rf_intl::RelativeUnit::parse(vals.get(1)?.as_str()?)?;
            l.format_relative(number(vals.first()?)?, unit, &rf_intl::RelativeOptions::from_options(&o).ok()?)
        }
        IntlFunc::List => {
            let items = text(vals.first()?);
            let items: Vec<&str> = if items.is_empty() { Vec::new() } else { items.split('\u{1f}').collect() };
            l.format_list(&items, &rf_intl::ListOptions::from_options(&o).ok()?)
        }
        IntlFunc::Plural => {
            let x = number(vals.first()?)?;
            let kind = o.choice("type", &[("cardinal", rf_intl::PluralType::Cardinal), ("ordinal", rf_intl::PluralType::Ordinal)]).ok()?.unwrap_or_default();
            let form = l.plural(x, kind).name();
            // {one: "# item", other: "# items"}: the text of the form
            match o.str(form).or_else(|| o.str("other")) {
                Some(t) => t.replace('#', &l.format_number(x, &rf_intl::NumberOptions::default())),
                None => form.to_string(),
            }
        }
    }))
}

/// Without rf-intl: plain numbers, the times as they came, English plural forms.
#[cfg(not(feature = "intl"))]
fn intl_impl(f: IntlFunc, vals: &[Value], names: &[&str], opt_values: &[Value], _locale: &str) -> Option<Value> {
    let opt = |k: &str| names.iter().position(|n| *n == k).and_then(|i| opt_values.get(i)).map(text);
    Some(Value::from(match f {
        IntlFunc::Number => text(vals.first()?),
        IntlFunc::Date => text(vals.first()?),
        IntlFunc::DateRange => format!("{} – {}", text(vals.first()?), text(vals.get(1)?)),
        IntlFunc::Relative => format!("{} {}", text(vals.first()?), text(vals.get(1)?)),
        IntlFunc::List => text(vals.first()?).split('\u{1f}').collect::<Vec<_>>().join(", "),
        IntlFunc::Plural => {
            let x = number(vals.first()?)?;
            let form = if x == 1.0 { "one" } else { "other" };
            match opt(form).or_else(|| opt("other")) {
                Some(t) => t.replace('#', &number_text(x)),
                None => form.to_string(),
            }
        }
    }))
}

fn rows(agg: Agg, name: usize, field: &str, scope: &mut dyn Scope) -> Value {
    if agg == Agg::Items {
        let mut out = String::new();
        let mut first = true;
        scope.each(name, field, &mut |v| {
            if !first {
                out.push('\u{1f}');
            }
            first = false;
            out.push_str(&text(v));
        });
        return Value::from(out);
    }
    let (mut count, mut sum, mut low, mut high, mut all) = (0i64, 0.0f64, f64::INFINITY, f64::NEG_INFINITY, true);
    scope.each(name, field, &mut |v| {
        if truthy(v) {
            count += 1;
        } else {
            all = false;
        }
        if let Some(f) = number(v) {
            sum += f;
            low = low.min(f);
            high = high.max(f);
        }
    });
    match agg {
        Agg::Items => Value::Null,
        Agg::Count => Value::Int(count),
        Agg::Sum => num(sum),
        Agg::Any => Value::Bool(count > 0),
        Agg::All => Value::Bool(all),
        // (an empty list has no smallest row)
        Agg::Min => if low.is_finite() { num(low) } else { Value::Null },
        Agg::Max => if high.is_finite() { num(high) } else { Value::Null },
    }
}

/// Split a text with bindings into its pieces. `{` starts a binding and
/// the `}` that closes it ends it (texts in quotes and brackets inside
/// are skipped). Err: the place of a `{` that is not closed.
pub fn split(text: &str) -> Result<Vec<Part<'_>>, usize> {
    let b = text.as_bytes();
    let (mut out, mut from, mut i) = (Vec::new(), 0, 0);
    while i < b.len() {
        if b[i] != b'{' {
            i += 1;
            continue;
        }
        let open = i;
        let (mut depth, mut quote) = (0, None);
        let mut close = None;
        while i < b.len() {
            match (quote, b[i]) {
                (Some(_), b'\\') => i += 1,
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(b[i]),
                (None, b'{') => depth += 1,
                (None, b'}') => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(i);
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let Some(close) = close else { return Err(open) };
        if open > from {
            out.push(Part::Text(&text[from..open]));
        }
        out.push(Part::Expr(&text[open + 1..close]));
        i = close + 1;
        from = i;
    }
    if from < b.len() {
        out.push(Part::Text(&text[from..]));
    }
    Ok(out)
}

/// Parsed expressions by their text, so that a row of a list or an
/// instance of a component does not parse again.
#[derive(Default)]
pub(crate) struct Cache {
    /// One map per [`Form`].
    maps: [std::collections::HashMap<Box<str>, Arc<Expr>>; 3],
    /// The expressions of markup, parsed when it loads (also those of
    /// parts that are not built then: a `<show>` that is false, a
    /// template), one map per [`Form`]. They stay: the part is built
    /// later with what was parsed then. (Markup is as large as its files;
    /// expressions made in code can be any number: those are forgotten.)
    kept: [std::collections::HashMap<Box<str>, Arc<Expr>>; 3],
    /// Markup is being loaded: new expressions are kept.
    pub keep: bool,
}

/// At most this many expressions of markup are kept per [`Form`].
const KEPT: usize = 1 << 16;

/// How a source text is read.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Form {
    Value = 0,
    Handler = 1,
    Text = 2,
}

impl Cache {
    pub fn get(&mut self, src: &str, form: Form) -> Result<Arc<Expr>, ExprError> {
        let f = form as usize;
        if let Some(e) = self.kept[f].get(src) {
            return Ok(e.clone());
        }
        if let Some(e) = self.maps[f].get(src) {
            let e = e.clone();
            if self.keep && self.kept[f].len() < KEPT {
                // (now markup has it too: it stays)
                self.maps[f].remove(src);
                self.kept[f].insert(Box::from(src), e.clone());
            }
            return Ok(e);
        }
        let e = match form {
            Form::Text => {
                let parts = split(src).map_err(|at| ExprError { col: at + 1, message: "a '{' in a text starts a binding and needs its '}'; write &#123; for a brace as text".into() })?;
                Expr::template(src, &parts)?
            }
            _ => Expr::parse(src, form == Form::Handler)?,
        };
        let e = Arc::new(e);
        // (a limit all the same: documents from outside can be large)
        if self.keep && self.kept[f].len() < KEPT {
            self.kept[f].insert(Box::from(src), e.clone());
            return Ok(e);
        }
        let map = &mut self.maps[f];
        if map.len() >= 4096 {
            // forget the ones nothing uses any more
            map.retain(|_, e| Arc::strong_count(e) > 1);
        }
        map.insert(Box::from(src), e.clone());
        Ok(e)
    }
}

#[cfg(test)]
#[path = "expr_tests.rs"]
mod tests;
