//! Grammars: what the tokenizer knows about a language, read from a small
//! text file.
//!
//! A grammar is a set of **states**. Each state has **rules**: a regex, the
//! kind of token it makes, and what happens to the state stack after it
//! (`push name`, `pop`, `goto name`). At each place in a line the rule with
//! the longest match wins (the earlier rule on a tie); a character no rule
//! matches is a token of the state's own kind. Words found by a `word` rule
//! are looked up in the word lists (`keyword`, `type`, ...).
//!
//! The format, one statement per line (`#` starts a comment line):
//!
//! ```text
//! name Rust
//! aliases rust rs              # language names and file extensions
//! comment // /* */             # line comment, block comment (for Ctrl+/)
//! brackets () [] {}            # matched, highlighted and folded
//! pairs () [] {} "" ''         # closed when the opening one is typed
//! indent { ( [ :               # a line ending in one indents the next
//! fold brackets                # or `indent` (Python)
//! keyword fn let if else       # word lists, may repeat
//! type u8 bool
//! constant true false
//! call function                # a word before `(` gets this kind
//!
//! state main                   # the first state is where lines start
//!   //.*            comment
//!   /\*             comment push block
//!   "               string  push str
//!   [A-Za-z_]\w*    word
//! state block comment          # characters no rule takes: comment
//!   \*/             comment pop
//! state str string line        # `line`: the state ends with the line
//!   \\.             escape
//!   "               string pop
//! ```
//!
//! A rule's regex ends at the first space outside a `[...]` class; write
//! a space as `\x20` or `[ ]`. A rule may end in trailing context,
//! `"[^"]*"(?=\s*:)`: the context must follow but is not part of the
//! token. `pop 2` leaves two states at once. `word=type` looks a word up
//! and gives it `type` when it is in no list.

use crate::regex::{Cache, Error as RegexError, Options, Prog};
use rf_util::FastMap;
use std::sync::Arc;

/// What a token is. The editor and the Markdown viewer color each kind
/// with the CSS variable [`Kind::css_var`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    #[default]
    Plain,
    Keyword,
    Type,
    Function,
    Macro,
    String,
    Escape,
    Number,
    Constant,
    Comment,
    Operator,
    Punctuation,
    Variable,
    Property,
    Tag,
    Attribute,
    Heading,
    Emphasis,
    Link,
    Invalid,
}

impl Kind {
    /// Every kind, in order.
    pub const ALL: [Kind; 20] = [
        Kind::Plain,
        Kind::Keyword,
        Kind::Type,
        Kind::Function,
        Kind::Macro,
        Kind::String,
        Kind::Escape,
        Kind::Number,
        Kind::Constant,
        Kind::Comment,
        Kind::Operator,
        Kind::Punctuation,
        Kind::Variable,
        Kind::Property,
        Kind::Tag,
        Kind::Attribute,
        Kind::Heading,
        Kind::Emphasis,
        Kind::Link,
        Kind::Invalid,
    ];

    /// The name in grammar files and CSS classes (`keyword`).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Plain => "plain",
            Kind::Keyword => "keyword",
            Kind::Type => "type",
            Kind::Function => "function",
            Kind::Macro => "macro",
            Kind::String => "string",
            Kind::Escape => "escape",
            Kind::Number => "number",
            Kind::Constant => "constant",
            Kind::Comment => "comment",
            Kind::Operator => "operator",
            Kind::Punctuation => "punctuation",
            Kind::Variable => "variable",
            Kind::Property => "property",
            Kind::Tag => "tag",
            Kind::Attribute => "attribute",
            Kind::Heading => "heading",
            Kind::Emphasis => "emphasis",
            Kind::Link => "link",
            Kind::Invalid => "invalid",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The CSS variable that colors it: `--rf-code-keyword`. Plain text uses
    /// `--rf-code-fg`.
    pub fn css_var(self) -> &'static str {
        match self {
            Kind::Plain => "--rf-code-fg",
            Kind::Keyword => "--rf-code-keyword",
            Kind::Type => "--rf-code-type",
            Kind::Function => "--rf-code-function",
            Kind::Macro => "--rf-code-macro",
            Kind::String => "--rf-code-string",
            Kind::Escape => "--rf-code-escape",
            Kind::Number => "--rf-code-number",
            Kind::Constant => "--rf-code-constant",
            Kind::Comment => "--rf-code-comment",
            Kind::Operator => "--rf-code-operator",
            Kind::Punctuation => "--rf-code-punctuation",
            Kind::Variable => "--rf-code-variable",
            Kind::Property => "--rf-code-property",
            Kind::Tag => "--rf-code-tag",
            Kind::Attribute => "--rf-code-attribute",
            Kind::Heading => "--rf-code-heading",
            Kind::Emphasis => "--rf-code-emphasis",
            Kind::Link => "--rf-code-link",
            Kind::Invalid => "--rf-code-invalid",
        }
    }
}

/// One token of a line: it ends at byte `end` (it starts where the one
/// before it ends, or at 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub end: u32,
    pub kind: Kind,
}

/// How lines fold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldBy {
    /// From an opening bracket to its closing one.
    Brackets,
    /// A line and the lines below it that are indented more.
    Indent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    Stay,
    Push(u16),
    Pop(u8),
    Goto(u16),
}

#[derive(Clone, Copy, Debug)]
struct Rule {
    /// None: a word, looked up in the word lists; the kind is the fallback.
    lookup: bool,
    kind: Kind,
    then: Then,
    /// A rule with trailing context (`body(?=after)`): the program of
    /// `body` alone, which gives the token's end (index in `Grammar::bodies`).
    body: Option<u16>,
}

#[derive(Debug)]
struct State {
    name: String,
    prog: Prog,
    rules: Vec<Rule>,
    /// The kind of characters no rule takes.
    kind: Kind,
    /// Ends with the line.
    line: bool,
}

/// A language for the tokenizer. Make one with [`Grammar::parse`]; the
/// built-in ones come from [`crate::grammar()`].
#[derive(Debug)]
pub struct Grammar {
    pub name: String,
    /// Language names and file extensions, lower case.
    pub aliases: Vec<String>,
    pub line_comment: Option<String>,
    pub block_comment: Option<(String, String)>,
    pub brackets: Vec<(char, char)>,
    /// Typed opening characters that get their closing one.
    pub pairs: Vec<(char, char)>,
    /// A line that ends in one of these indents the next line.
    pub indent_after: Vec<char>,
    pub fold: FoldBy,
    states: Vec<State>,
    words: FastMap<String, Kind>,
    call: Option<Kind>,
    /// Programs of rule bodies that have trailing context.
    bodies: Vec<Prog>,
}

/// Why a grammar file could not be read: the line (from 1) and the problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarError {
    pub line: usize,
    pub msg: String,
}

impl std::fmt::Display for GrammarError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "grammar line {}: {}", self.line, self.msg)
    }
}

impl std::error::Error for GrammarError {}

/// Split off the regex at the start of a rule line: up to the first space
/// outside a class.
fn split_regex(s: &str) -> (&str, &str) {
    let (mut class, mut esc) = (false, false);
    for (i, c) in s.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '\\' => esc = true,
            '[' if !class => class = true,
            ']' if class => class = false,
            c if c.is_whitespace() && !class => return (&s[..i], s[i..].trim_start()),
            _ => {}
        }
    }
    (s, "")
}

fn pair_list(words: &[&str], line: usize) -> Result<Vec<(char, char)>, GrammarError> {
    words
        .iter()
        .map(|w| {
            let mut cs = w.chars();
            match (cs.next(), cs.next(), cs.next()) {
                (Some(a), Some(b), None) => Ok((a, b)),
                _ => Err(GrammarError { line, msg: format!("'{w}' is not a pair of two characters") }),
            }
        })
        .collect()
}

impl Grammar {
    /// Read a grammar file (see the module docs for the format).
    pub fn parse(src: &str) -> Result<Grammar, GrammarError> {
        let mut g = Grammar {
            name: String::new(),
            aliases: Vec::new(),
            line_comment: None,
            block_comment: None,
            brackets: Vec::new(),
            pairs: Vec::new(),
            indent_after: Vec::new(),
            fold: FoldBy::Brackets,
            states: Vec::new(),
            words: FastMap::default(),
            call: None,
            bodies: Vec::new(),
        };
        // states as (name, kind, line, rules as (line, regex, rest))
        type RawState<'a> = (String, Kind, bool, Vec<(usize, &'a str, &'a str)>);
        let mut raw: Vec<RawState> = Vec::new();
        for (n, line) in src.lines().enumerate() {
            let n = n + 1;
            let indented = line.starts_with([' ', '\t']);
            let t = line.trim();
            if t.is_empty() || (t.starts_with('#') && !indented) {
                continue;
            }
            if indented {
                let Some(st) = raw.last_mut() else { return Err(GrammarError { line: n, msg: "a rule before any state".into() }) };
                let (re, rest) = split_regex(t);
                st.3.push((n, re, rest));
                continue;
            }
            let (key, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
            let words: Vec<&str> = rest.split_whitespace().collect();
            let err = |msg: &str| GrammarError { line: n, msg: msg.to_string() };
            match key {
                "name" => g.name = rest.trim().to_string(),
                "aliases" => g.aliases.extend(words.iter().map(|w| w.to_lowercase())),
                "comment" => {
                    g.line_comment = words.first().map(|s| s.to_string()).filter(|s| s != "-");
                    if let [_, a, b] = words[..] {
                        g.block_comment = Some((a.to_string(), b.to_string()));
                    }
                }
                "brackets" => g.brackets = pair_list(&words, n)?,
                "pairs" => g.pairs = pair_list(&words, n)?,
                "indent" => g.indent_after = words.iter().filter_map(|w| w.chars().next()).collect(),
                "fold" => {
                    g.fold = match rest.trim() {
                        "brackets" => FoldBy::Brackets,
                        "indent" => FoldBy::Indent,
                        _ => return Err(err("fold is 'brackets' or 'indent'")),
                    }
                }
                "call" => g.call = Some(Kind::from_name(rest.trim()).ok_or_else(|| err("unknown kind"))?),
                "state" => {
                    let name = words.first().ok_or_else(|| err("a state needs a name"))?.to_string();
                    let mut kind = Kind::Plain;
                    let mut line_end = false;
                    for w in &words[1..] {
                        match *w {
                            "line" => line_end = true,
                            w => kind = Kind::from_name(w).ok_or_else(|| err(&format!("unknown kind '{w}'")))?,
                        }
                    }
                    raw.push((name, kind, line_end, Vec::new()));
                }
                k => match Kind::from_name(k) {
                    Some(kind) => {
                        for w in words {
                            g.words.insert(w.to_string(), kind);
                        }
                    }
                    None => return Err(err(&format!("unknown statement '{k}'"))),
                },
            }
        }
        if raw.is_empty() {
            return Err(GrammarError { line: 0, msg: "no states".into() });
        }
        let names: Vec<String> = raw.iter().map(|s| s.0.clone()).collect();
        let find = |name: &str, line: usize| names.iter().position(|s| s == name).map(|i| i as u16).ok_or(GrammarError { line, msg: format!("no state '{name}'") });
        for (name, kind, line_end, rules) in &raw {
            let mut res = Vec::new();
            let mut out = Vec::new();
            for &(n, re, rest) in rules {
                let mut ws = rest.split_whitespace();
                let kw = ws.next().ok_or(GrammarError { line: n, msg: "a rule needs a kind".into() })?;
                let (lookup, kind) = match kw.split_once('=') {
                    Some(("word", k)) => (true, Kind::from_name(k).ok_or(GrammarError { line: n, msg: format!("unknown kind '{k}'") })?),
                    _ if kw == "word" => (true, Kind::Plain),
                    _ => (false, Kind::from_name(kw).ok_or(GrammarError { line: n, msg: format!("unknown kind '{kw}'") })?),
                };
                let then = match (ws.next(), ws.next()) {
                    (None, _) => Then::Stay,
                    (Some("pop"), c) => Then::Pop(c.map_or(Ok(1), str::parse).map_err(|_| GrammarError { line: n, msg: "pop takes a count".into() })?),
                    (Some("push"), Some(s)) => Then::Push(find(s, n)?),
                    (Some("goto"), Some(s)) => Then::Goto(find(s, n)?),
                    (Some(w), _) => return Err(GrammarError { line: n, msg: format!("expected push, pop or goto, not '{w}'") }),
                };
                // trailing context: `body(?=after)` matches body and after,
                // and the token is the body
                let mut body = None;
                let mut re = re.to_string();
                if let Some(i) = re.rfind("(?=").filter(|_| re.ends_with(')')) {
                    let b = Prog::rules(&[&re[..i]], Options::default()).map_err(|e| GrammarError { line: n, msg: e.to_string() })?;
                    body = Some(g.bodies.len() as u16);
                    g.bodies.push(b);
                    re = format!("{}(?:{})", &re[..i], &re[i + 3..re.len() - 1]);
                }
                res.push(re);
                out.push(Rule { lookup, kind, then, body });
            }
            let refs: Vec<&str> = res.iter().map(String::as_str).collect();
            let prog = if refs.is_empty() { Prog::rules(&["[^\\s\\S]"], Options::default()) } else { Prog::rules(&refs, Options::default()) };
            let prog = prog.map_err(|e: RegexError| {
                // name the rule whose pattern failed
                let line = rules.iter().zip(&res).find(|(_, re)| Prog::rules(&[re.as_str()], Options::default()).is_err()).map_or(0, |(r, _)| r.0);
                GrammarError { line, msg: e.to_string() }
            })?;
            g.states.push(State { name: name.clone(), prog, rules: out, kind: *kind, line: *line_end });
        }
        Ok(g)
    }

    /// True when `name` (a language name or file extension) is this grammar.
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name) || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
    }

    /// Number of states (a stack holds indices below this).
    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    /// The name of state `i`.
    pub fn state_name(&self, i: usize) -> &str {
        &self.states[i].name
    }

    /// The kind of a word (from the word lists), if it is in one.
    pub fn word_kind(&self, word: &str) -> Option<Kind> {
        self.words.get(word).copied()
    }

    /// Every word of the word lists with its kind (for completions).
    pub fn words(&self) -> impl Iterator<Item = (&str, Kind)> {
        self.words.iter().map(|(w, k)| (w.as_str(), *k))
    }

    /// Tokenize one line (without its `\n`). `stack` is the state stack
    /// at the line start (an empty stack is the first state) and is left
    /// as it is at the line end. `caches` holds one cache per state (it
    /// grows as needed). Tokens are added to `out`, neighbours of the same
    /// kind joined.
    pub fn tokenize_line(&self, line: &str, stack: &mut Vec<u16>, caches: &mut Vec<Cache>, out: &mut Vec<Token>) {
        // one cache per state, then one per rule body
        let n = self.states.len() + self.bodies.len();
        if caches.len() < n {
            caches.resize_with(n, Cache::new);
        }
        let first = out.len();
        let push = |out: &mut Vec<Token>, end: usize, kind: Kind| {
            let n = out.len();
            match out.last_mut() {
                Some(t) if t.kind == kind && n > first => t.end = end as u32,
                _ => out.push(Token { end: end as u32, kind }),
            }
        };
        let mut at = 0;
        let bytes = line.as_bytes();
        while at < line.len() {
            let si = stack.last().map_or(0, |&s| s as usize);
            let st = &self.states[si];
            match st.prog.longest_at(&mut caches[si], line, at) {
                Some((mut end, r)) => {
                    let rule = st.rules[r as usize];
                    if let Some(b) = rule.body {
                        let k = self.states.len() + b as usize;
                        end = self.bodies[b as usize].longest_at(&mut caches[k], line, at).map_or(end, |m| m.0.min(end));
                    }
                    let mut kind = rule.kind;
                    if rule.lookup {
                        kind = match self.words.get(&line[at..end]) {
                            Some(k) => *k,
                            None => {
                                // a call: the next character that is not a space is '('
                                let next = line[end..].bytes().find(|b| *b != b' ');
                                match self.call {
                                    Some(k) if next == Some(b'(') => k,
                                    _ => rule.kind,
                                }
                            }
                        };
                    }
                    push(out, end, kind);
                    match rule.then {
                        Then::Stay => {}
                        Then::Push(s) => stack.push(s),
                        Then::Pop(k) => {
                            let keep = stack.len().saturating_sub(k as usize);
                            stack.truncate(keep);
                        }
                        Then::Goto(s) => {
                            stack.pop();
                            stack.push(s);
                        }
                    }
                    at = end;
                }
                None => {
                    // one character of the state's own kind
                    let len = if bytes[at] < 0x80 { 1 } else { line[at..].chars().next().map_or(1, char::len_utf8) };
                    at += len;
                    push(out, at, st.kind);
                }
            }
        }
        // states that end with the line
        while stack.last().is_some_and(|&s| self.states[s as usize].line) {
            stack.pop();
        }
    }

    /// Tokenize a whole text: (byte range, kind) for every token that is
    /// not plain, in order. For snippets such as Markdown code blocks.
    pub fn highlight(&self, text: &str) -> Vec<(std::ops::Range<usize>, Kind)> {
        let mut out = Vec::new();
        let (mut stack, mut caches, mut toks) = (Vec::new(), Vec::new(), Vec::new());
        let mut base = 0;
        for line in text.split('\n') {
            toks.clear();
            self.tokenize_line(line, &mut stack, &mut caches, &mut toks);
            let mut at = 0;
            for t in &toks {
                let end = t.end as usize;
                if t.kind != Kind::Plain {
                    out.push((base + at..base + end, t.kind));
                }
                at = end;
            }
            base += line.len() + 1;
        }
        out
    }
}

// ---- the built-in grammars and the registry ----------------------------------------

/// The grammar files that ship with the crate.
pub const BUILTIN: &[(&str, &str)] = &[
    ("rust", include_str!("grammars/rust.syntax")),
    ("c", include_str!("grammars/c.syntax")),
    ("json", include_str!("grammars/json.syntax")),
    ("css", include_str!("grammars/css.syntax")),
    ("xml", include_str!("grammars/xml.syntax")),
    ("markdown", include_str!("grammars/markdown.syntax")),
    ("glsl", include_str!("grammars/glsl.syntax")),
    ("python", include_str!("grammars/python.syntax")),
    ("javascript", include_str!("grammars/javascript.syntax")),
];

fn registry() -> &'static std::sync::Mutex<Vec<Arc<Grammar>>> {
    static R: std::sync::OnceLock<std::sync::Mutex<Vec<Arc<Grammar>>>> = std::sync::OnceLock::new();
    // the built-in files are read once, when a grammar is first asked for
    R.get_or_init(|| std::sync::Mutex::new(BUILTIN.iter().map(|b| Arc::new(Grammar::parse(b.1).expect("built-in grammars are valid"))).collect()))
}

/// Make a grammar known to [`grammar`] (it wins over a built-in one with
/// the same name or alias).
pub fn register(g: Grammar) -> Arc<Grammar> {
    let g = Arc::new(g);
    registry().lock().unwrap().insert(0, g.clone());
    g
}

/// The grammar for a language name or file extension (`rust`, `rs`,
/// `glsl`, `tsx`), built-in or registered. None: no such language.
pub fn grammar(name: &str) -> Option<Arc<Grammar>> {
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() {
        return None;
    }
    registry().lock().unwrap().iter().find(|g| g.is(name)).cloned()
}

/// The grammar for a file path, by its extension (`src/main.rs`).
pub fn grammar_for_path(path: &str) -> Option<Arc<Grammar>> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = file.rsplit_once('.').map(|(_, e)| e)?;
    grammar(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(g: &Grammar, lines: &[&str]) -> Vec<Vec<(String, Kind)>> {
        let (mut stack, mut caches) = (Vec::new(), Vec::new());
        lines
            .iter()
            .map(|l| {
                let mut out = Vec::new();
                g.tokenize_line(l, &mut stack, &mut caches, &mut out);
                let mut at = 0;
                out.iter()
                    .map(|t| {
                        let s = l[at..t.end as usize].to_string();
                        at = t.end as usize;
                        (s, t.kind)
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn every_builtin_grammar_parses() {
        for (name, src) in BUILTIN {
            let g = Grammar::parse(src).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!g.name.is_empty() && !g.aliases.is_empty(), "{name}");
        }
        for name in ["rs", "rust", "c", "cpp", "h", "json", "css", "xml", "rfml", "html", "md", "glsl", "hlsl", "frag", "py", "js", "ts", "tsx"] {
            assert!(grammar(name).is_some(), "no grammar for {name}");
        }
        assert!(grammar("cobol").is_none());
        assert_eq!(grammar_for_path("src/lib.rs").unwrap().name, "Rust");
    }

    #[test]
    fn rust_tokens_and_states() {
        let g = grammar("rust").unwrap();
        let t = toks(&g, &["fn main() { let s = \"a\\n\"; /* x", "still */ x.len() // c"]);
        let kinds = |l: &Vec<(String, Kind)>| l.iter().filter(|t| t.1 != Kind::Plain).map(|t| (t.0.trim().to_string(), t.1)).collect::<Vec<_>>();
        let k0 = kinds(&t[0]);
        assert!(k0.contains(&("fn".into(), Kind::Keyword)), "{k0:?}");
        assert!(k0.contains(&("main".into(), Kind::Function)), "{k0:?}");
        assert!(k0.contains(&("\\n".into(), Kind::Escape)), "{k0:?}");
        assert_eq!(k0.last().unwrap(), &("/* x".to_string(), Kind::Comment));
        let k1 = kinds(&t[1]);
        assert_eq!(k1[0], ("still */".to_string(), Kind::Comment));
        assert!(k1.contains(&("len".into(), Kind::Function)));
        assert_eq!(k1.last().unwrap(), &("// c".to_string(), Kind::Comment));
    }

    /// The non-plain tokens of `src` in language `lang` as "text:kind".
    fn spans(lang: &str, src: &str) -> Vec<String> {
        grammar(lang).unwrap().highlight(src).into_iter().map(|(r, k)| format!("{}:{}", src[r].trim(), k.name())).collect()
    }

    #[test]
    fn every_language_colors_its_basics() {
        let has = |lang: &str, src: &str, want: &[&str]| {
            let got = spans(lang, src);
            for w in want {
                assert!(got.iter().any(|g| g == w), "{lang}: no {w} in {got:?}");
            }
        };
        has("c", "#include <stdio.h>\nint main(void) { return 0x1F; } // x", &["#include <stdio.h>:macro", "int:type", "main:function", "return:keyword", "0x1F:number", "// x:comment"]);
        has("json", r#"{"a": [1.5, true, "s\n"]}"#, &[r#""a":property"#, "1.5:number", "true:constant", r"\n:escape"]);
        has("css", ".btn:hover { color: #fff; width: 10px }", &[".btn:tag", ":hover:attribute", "color:property", "#fff:number", "10px:number"]);
        has("rfml", "<box id=\"a\" style={x}><!-- c --></box>", &["<box:tag", "id:attribute", "\"a\":string", "{x}:variable", "<!-- c -->:comment"]);
        has("md", "# Title\nsome **bold** and `code` [l](u)\n```rust\nfn x\n```", &["# Title:heading", "**bold**:keyword", "`code`:string", "[l](u):link", "fn x:string"]);
        has("glsl", "uniform vec4 c;\nvoid main() { gl_FragColor = c * 2.0; }", &["uniform:keyword", "vec4:type", "main:function", "gl_FragColor:variable", "2.0:number"]);
        has("hlsl", "float4 ps(float2 uv : TEXCOORD0) : SV_Target { return 1; }", &["float4:type", "ps:function", "SV_Target:variable"]);
        has("py", "def f(x):\n    \"\"\"doc\n    more\"\"\"\n    return f'{x}' # c", &["def:keyword", "f:function", "more\"\"\":string", "{x}:variable", "# c:comment"]);
        has("ts", "const x: number = `a${b}c`; // n\nclass A extends B {}", &["const:keyword", "number:type", "${:punctuation", "// n:comment", "A:type", "extends:keyword"]);
    }

    #[test]
    fn grammar_errors_name_the_line() {
        let e = Grammar::parse("name X\nstate main\n  (abc  string\n").unwrap_err();
        assert_eq!(e.line, 3);
        let e = Grammar::parse("name X\nstate main\n  a string push nowhere\n").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(Grammar::parse("name X\nfrobnicate\n").is_err());
        assert_eq!(split_regex(r"[ a]+\x20 string"), (r"[ a]+\x20", "string"));
    }
}
