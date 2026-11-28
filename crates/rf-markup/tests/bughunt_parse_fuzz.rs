//! Bug hunt 2026-11-28: random text into every parser of rf-markup.
//! Nothing may panic, and no parse may take long.
//!
//! A longer run: `RF_SEED=7 RF_CASES=2000000 cargo test -p rf-markup --test bughunt_parse_fuzz`

mod common;

use common::Tree;
use rf_markup::{content_text, matches, parse_declarations, parse_document, parse_media_query, parse_selectors, parse_stylesheet_partial};
use std::time::Instant;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

const CSS_TOKENS: &[&str] = &[
    "{", "}", "(", ")", "[", "]", ":", ";", ",", ".", "#", ">", "+", "~", "*", "&", "!", "@", "/", "\\", "\"", "'", "-", "--", "=", "^=", "$=", "*=", "|=", "~=", "|", " ", "\n", "\t", "/*", "*/", "<!--", "-->", "%", "e", "E", "0", "1", "-1", "1e9", "1e999",
    "-1e999", "0.5", ".5", "1.", "9999999999999999999999", "NaN", "inf", "infinity", "px", "em", "rem", "vw", "vh", "deg", "rad", "turn", "s", "ms", "fr", "ch", "ex", "dvh", "cqw", "a", "b", "box", "text", "x", "id", "class", "width", "height", "color",
    "background", "background-color", "transform", "transition", "animation", "font", "font-family", "margin", "padding", "border", "grid-template-columns", "grid-area", "grid-template-areas", "flex", "inset", "content", "filter", "clip-path",
    "box-shadow", "red", "#fff", "#12345", "#1234567890", "rgb(", "rgba(", "hsl(", "oklch(", "color-mix(", "in srgb", "var(", "var(--a", "calc(", "min(", "max(", "clamp(", "url(", "attr(", "repeat(", "minmax(", "auto-fill", "auto-fit", "span",
    "linear-gradient(", "radial-gradient(", "conic-gradient(", "to right", "at", "cubic-bezier(", "steps(", "translate(", "rotate(", "scale(", "matrix(", "matrix3d(", "perspective(", "blur(", "drop-shadow(", "polygon(", "circle(", "inset(", "path(",
    ":hover", ":focus", ":not(", ":is(", ":where(", ":has(", ":nth-child(", ":nth-last-child(", ":nth-of-type(", "2n+1", "-n+3", "n", "odd", "even", "of", "::before", "::after", "::part(", ":root", ":first-child", ":checked", "@media", "@container",
    "@supports", "@layer", "@keyframes", "@font-face", "@import", "@property", "@scope", "@starting-style", "@namespace", "@charset", "and", "or", "not", "only", "screen", "min-width", "max-width", "prefers-color-scheme", "dark", "<", "<=", ">=",
    "from", "to", "50%", "!important", "initial", "inherit", "unset", "revert", "none", "auto", "all", "infinite", "syntax", "inherits", "initial-value", "'<length>'", "'*'", "to (", "i", "s", "\u{0}", "\u{feff}", "é", "\u{1F600}", "\u{202e}", "\\0",
    "\\ffffff ", "\\\n", "u+", "U+0-10FFFF",
];

const MARKUP_TOKENS: &[&str] = &[
    "<", ">", "</", "/>", "<!--", "-->", "<!", "<?", "?>", "<![CDATA[", "]]>", "=", "\"", "'", " ", "\n", "&", "&amp;", "&lt;", "&#x0;", "&#xD800;", "&#99999999999;", "&#;", "&bogus;", "{", "}", "{{", "}}", "{a.b}", "box", "text", "span", "style",
    "script", "include", "component", "slot", "repeat", "template", "svg", "path", "image", "input", "x-y", "id", "class", "src", "name", "each", "in", "if", "style", "on-click", "d", "width", "a", "b", "0", "1", ":", "-", ".", "#", "/", "\\",
    "\u{0}", "\u{feff}", "é", "\u{1F600}", "<style>", "</style>", "<box>", "</box>", "<text>", "</text>", "<component name=\"c\">", "</component>", "<c/>", "<slot/>", "<include src=\"a\"/>", "a { width: 1 }", "@media (x) {",
];

/// Single characters: the parsers slice text by byte offsets, so a
/// character of two or four bytes next to any ASCII letter is a test.
const CHARS: &[&str] = &[
    "o", "f", "n", "a", "t", "r", "d", "i", "x", "e", "v", "u", "l", "\u{e9}", "\u{5d0}", "\u{1F600}", "\u{130}", "(", ")", " ", " ", ":", "2", "+", "-", "'", "\"", "\\", ",", ".", "#", "{", "}", ";", "[", "]", "=", "/", "*", "@", "%", "!", "<", ">", "&", "\n", "|", "~", "^", "$",
];

/// Words that start the paths with slices in them, then single characters.
const STARTS: &[&str] = &[
    ":nth-child(", ":nth-last-child(2 ", ":nth-of-type(", ":lang(", ":dir(", ":not(", ":is(", ":has(", "[", "[a=", "[a i", "::part(", ".", "#", "@media (", "@media ", "@container ", "@supports (", "@layer ", "@import ", "@font-face { src: ", "@property --",
    "@keyframes ", "a { content: ", "a { --v: ", "a { width: var(", "a { color: rgb(", "a { background: url(", "a { font: ", "a { transition: ", "a { grid-template-areas: '", "a { animation: ", "a { border: ", "a { flex: ", "a { ", "@scope (", "&",
    "<a b=", "<a b='", "<a {", "<a b={", "<!--", "<![CDATA[", "&#", "&", "<style>", "<a><", "</", "<a ", "<include src=", "<component name=", "<repeat each=", "<text>{",
];

fn char_soup(r: &mut Rng, max: usize) -> String {
    let mut s = String::new();
    for _ in 0..r.below(3) {
        s.push_str(r.pick(STARTS));
        for _ in 0..r.below(max) {
            s.push_str(r.pick(CHARS));
        }
    }
    s
}

fn soup(r: &mut Rng, tokens: &[&str], max: usize) -> String {
    if r.below(3) == 0 {
        return char_soup(r, max.min(12));
    }
    let mut s = String::new();
    for _ in 0..r.below(max) {
        s.push_str(r.pick(tokens));
        if r.below(3) == 0 {
            s.push(' ');
        }
    }
    s
}

/// Change a text that parses: cut, double or swap pieces at char boundaries.
fn mutate(r: &mut Rng, src: &str, tokens: &[&str]) -> String {
    let mut s = src.to_string();
    for _ in 0..1 + r.below(4) {
        let cut = |r: &mut Rng, s: &str| {
            let mut i = r.below(s.len() + 1);
            while !s.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let (a, b) = (cut(r, &s), cut(r, &s));
        let (a, b) = (a.min(b), a.max(b));
        match r.below(4) {
            0 => s.replace_range(a..b, ""),
            1 => {
                let t = if r.below(2) == 0 { r.pick(tokens) } else { r.pick(CHARS) };
                s.insert_str(a, t)
            }
            2 => {
                let piece = s[a..b].to_string();
                s.insert_str(a, &piece);
            }
            _ => s.truncate(a),
        }
    }
    s
}

const GOOD_CSS: &[&str] = &[
    "box > text:nth-child(2n+1 of .a):not(.b, #c) ~ span[kind^=x i]::before { content: attr(kind) 'x'; color: rgb(1 2 3 / 50%) }",
    "@media (min-width: 500px) and (prefers-color-scheme: dark), not screen { .a { width: calc(100% - 2em * 3) } }",
    "@container side (min-width: 10em) { .a { transform: translate(1px, 2%) rotate(45deg) scale(1.5) } }",
    "@keyframes spin { from { opacity: 0 } 50% { opacity: 0.5 } to { transform: rotate(360deg) } } .a { animation: spin 1s cubic-bezier(0.1, 0.7, 1, 0.1) infinite alternate }",
    "@layer a, b; @layer a { .x { font: italic 600 15px/1.4 mono } } @supports (display: grid) and (not (float: left)) { .y { inset: 1px 2px } }",
    "@property --p { syntax: '<length> | <color>+'; inherits: false; initial-value: 2px } .z { --p: 7px; padding: var(--p, var(--q, 1px)) }",
    ".g { display: grid; grid-template-columns: repeat(auto-fill, minmax(100px, 1fr)) [a] 2fr; grid-template-areas: 'a b' 'c d'; grid-area: 1 / 2 / span 3 / -1 }",
    ".b { background: linear-gradient(to right, red 0%, #00f 50%, rgba(0,0,0,0) 100%), url(a.png) no-repeat center / cover; box-shadow: inset 0 1px 2px #000, 0 0 5px red }",
    ".n { & > .m { color: red } &:hover { color: blue } .o & { width: 1 } @media (x) { height: 2 } }",
    "@scope (.a) to (.b) { text { color: red } } @font-face { font-family: X; src: url(x.ttf) format('truetype'), local(Y); unicode-range: U+0-7F } @import url(a.css) layer(q) screen;",
    ".f { filter: blur(2px) drop-shadow(1px 1px 2px red) brightness(1.2); clip-path: polygon(0 0, 100% 0, 50% 100%); transition: width 0.2s ease-in 0.1s, color 1s steps(4, jump-end) }",
];

const GOOD_MARKUP: &[&str] = &[
    "<box id=\"a\" class=\"b c\" style=\"width: 10; color: red\"><text>Hi &amp; bye {user.name}</text><image src=\"a.png\"/></box>",
    "<component name=\"card\"><box class=\"card\"><slot name=\"title\"/><slot/></box></component><box><card><text slot=\"title\">T</text><text>body</text></card></box>",
    "<box><style>.a { width: 1 } @media (min-width: 1px) { .a { height: 2 } }</style><repeat each=\"item in feed.items\"><text>{item.name}</text></repeat></box>",
    "<!-- c --><box><text>a<span class=\"em\">b<b>c</b></span>d</text><include src=\"x.rfml\"/><svg viewBox=\"0 0 10 10\"><path d=\"M0 0L10 10z\"/></svg></box>",
];

thread_local! {
    /// The text the parser got last, for the message of a panic.
    static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[track_caller]
fn timed<T>(what: &str, src: &str, f: impl FnOnce() -> T) -> T {
    LAST.with(|l| *l.borrow_mut() = src.to_string());
    let t = Instant::now();
    let out = f();
    let ms = t.elapsed().as_millis();
    assert!(ms < 2000, "{what} took {ms} ms for {} bytes: {src:?}", src.len());
    out
}

fn run(which: usize, r: &mut Rng) {
    match which {
        0 => {
            let s = if r.below(2) == 0 { soup(r, CSS_TOKENS, 60) } else { { let g = r.pick(GOOD_CSS); mutate(r, g, CSS_TOKENS) } };
            timed("stylesheet", &s, || drop(parse_stylesheet_partial(&s)));
        }
        1 => {
            let s = soup(r, CSS_TOKENS, 25);
            timed("selectors", &s, || drop(parse_selectors(&s)));
        }
        2 => {
            let s = soup(r, CSS_TOKENS, 25);
            timed("declarations", &s, || drop(parse_declarations(&s)));
        }
        3 => {
            let s = soup(r, CSS_TOKENS, 20);
            timed("media", &s, || drop(parse_media_query(&s)));
        }
        5 => {
            // the value of `content` (made into text when a ::before node is built)
            let s = match r.below(3) {
                0 => soup(r, CSS_TOKENS, 8),
                1 => {
                    let mut s = String::new();
                    (0..r.below(8)).for_each(|_| s.push_str(r.pick(CHARS)));
                    s
                }
                _ => format!("{}{}", r.pick(&["'a' ", "attr(", "attr(a, ", "'\\", "\"", "a", "at", "att", "attr"]), r.pick(CHARS)),
            };
            timed("content", &s, || drop(content_text(&s, &|name| Some(name.to_string()))));
        }
        6 => {
            // selectors that parse, matched against a small tree with odd attribute values
            let s = format!(
                "{}{}{}{}",
                r.pick(&["", "a ", "a > ", "* ~ ", ".c + "]),
                r.pick(&["b", "*", ".c", "#i", ""]),
                r.pick(&[":lang(", ":dir(", "[lang|=", "[k^=", "[k$=", "[k*=", "[k~=", "[k=", ":nth-child(", ":nth-last-of-type(", ":not(", ":has(", ":is("]),
                {
                    let mut t = String::new();
                    (0..1 + r.below(4)).for_each(|_| t.push_str(r.pick(&["x", "e", "\u{e9}", "\u{5d0}", "-", "2", "n", "+", " ", "'", "i", "\u{130}", "of", ".c", "a"])));
                    t
                }
            );
            let s = format!("{s}{}", if s.contains('[') { "]" } else { ")" });
            let odd = ["\u{e9}", "x\u{e9}", "\u{e9}-x", "\u{130}", "", "x", "en-US", "\u{5d0}\u{5d1}", "e\u{301}", "\u{1F600}"];
            let mut tree = Tree::new();
            let root = tree.add(None, "a", Some("i"), "c");
            tree.set_attr(root, "lang", r.pick(&odd));
            tree.set_attr(root, "dir", r.pick(&odd));
            for _ in 0..3 {
                let n = tree.add(Some(root), r.pick(&["b", "a"]), None, r.pick(&["c", "", "c d"]));
                tree.set_attr(n, "k", r.pick(&odd));
                if r.below(2) == 0 {
                    tree.set_attr(n, "lang", r.pick(&odd));
                }
                let m = tree.add(Some(n), "b", None, "");
                tree.set_attr(m, "k", r.pick(&odd));
            }
            timed("match", &s, || {
                if let Ok(list) = parse_selectors(&s) {
                    for sel in &list {
                        for i in 0..tree.nodes.len() {
                            let _ = matches(sel, tree.el(i));
                        }
                    }
                }
            });
        }
        _ => {
            let s = if r.below(2) == 0 { soup(r, MARKUP_TOKENS, 60) } else { { let g = r.pick(GOOD_MARKUP); mutate(r, g, MARKUP_TOKENS) } };
            timed("document", &s, || drop(parse_document(&s)));
        }
    }
}

/// Fails today at three places (see `docs/reviews/2026-11-28-bug-hunt.md`,
/// the three slices inside a character). 6 million cases found no other.
#[test]
#[ignore = "bug: three string slices inside a character (selector.rs:446, selector.rs:993, lib.rs:620)"]
fn random_text_never_panics_a_parser() {
    let seed = env_number("RF_SEED", 0xB06_4047);
    let cases = env_number("RF_CASES", 300_000);
    let mut r = Rng(seed | 1);
    let hook = std::panic::take_hook();
    let place = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let p = place.clone();
    std::panic::set_hook(Box::new(move |info| {
        *p.lock().unwrap() = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
    }));
    // one failure per place in the code
    let mut failures = std::collections::BTreeMap::<String, (usize, String)>::new();
    for case in 0..cases {
        let which = r.below(8);
        if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(which, &mut r))) {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            let at = place.lock().unwrap().clone();
            let entry = failures.entry(at).or_insert_with(|| (0, format!("case {case} (parser {which}): {msg}\n  input: {:?}", LAST.with(|l| l.borrow().clone()))));
            entry.0 += 1;
        }
    }
    std::panic::set_hook(hook);
    let text: Vec<String> = failures.iter().map(|(at, (n, first))| format!("{at} ({n} times), first: {first}")).collect();
    assert!(failures.is_empty(), "seed {seed:#x}: panics at {} places:\n{}", failures.len(), text.join("\n"));
}
