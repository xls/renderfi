//! Bug hunt: fuzz tests for the regex engine, the tokenizer and the
//! incremental highlighter (against a full highlight).
//! Tests marked `#[ignore = "bug: ..."]` fail because of a real bug.

use rf_syntax::regex::{Cache, Options, Regex};
use rf_syntax::{BUILTIN, Highlighter, Token, grammar};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

fn fuzz(seeds: std::ops::Range<u64>, f: impl Fn(u64) + std::panic::RefUnwindSafe) {
    let mut bad = Vec::new();
    for seed in seeds {
        if let Err(e) = std::panic::catch_unwind(|| f(seed)) {
            bad.push((seed, panic_text(e)));
        }
    }
    for (seed, msg) in bad.iter().take(30) {
        eprintln!("seed {seed}: {msg}");
    }
    assert!(bad.is_empty(), "{} seeds failed", bad.len());
}

/// Pieces of code lines in several languages, with nasty characters.
const CODE: &[&str] = &[
    "let x = 1;",
    "/*",
    "*/",
    "// c",
    "\"",
    "'",
    "`",
    "\\",
    "\\\"",
    "r#\"",
    "\"#",
    "{",
    "}",
    "(",
    ")",
    "<a b=\"c\">",
    "</a>",
    "<!--",
    "-->",
    "<![CDATA[",
    "]]>",
    "'''",
    "\"\"\"",
    "# h",
    "```",
    "${",
    "fn f(",
    "é",
    "\u{1F600}",
    "\u{0301}",
    "\u{202E}",
    "\u{0}",
    "\t",
    " ",
    "0x1F",
    "1e-9",
    "@media",
    "#fff",
    "key: value",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "\u{FFFF}",
    "\u{10FFFF}",
    "ǅ",
    "ß",
    "İ",
];

fn line(r: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..r.below(5) {
        s.push_str(r.pick(CODE));
        if r.below(3) == 0 {
            s.push(' ');
        }
    }
    s
}

fn tokens_ok(text: &str, toks: &[Token]) {
    let mut at = 0;
    for t in toks {
        let end = t.end as usize;
        assert!(end > at && end <= text.len() && text.is_char_boundary(end), "{text:?}: token end {end} after {at}");
        at = end;
    }
    assert_eq!(at, text.len(), "{text:?}: the tokens do not cover the line");
}

/// Every built-in grammar on nasty lines: tokens cover the line and end
/// on character boundaries.
#[test]
fn fuzz_tokenizer() {
    fuzz(0..1500, |seed| {
        let mut r = Rng::new(seed);
        let g = grammar(r.pick(BUILTIN).0).unwrap();
        let (mut stack, mut caches, mut toks) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..30 {
            let l = line(&mut r);
            toks.clear();
            g.tokenize_line(&l, &mut stack, &mut caches, &mut toks);
            tokens_ok(&l, &toks);
            assert!(stack.len() < 10_000, "the state stack grows without end");
        }
        let text: String = (0..10).map(|_| line(&mut r)).collect::<Vec<_>>().join("\n");
        for (range, _) in g.highlight(&text) {
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end) && range.start < range.end);
        }
    });
}

type Lines<'a> = std::iter::Map<std::slice::Iter<'a, String>, fn(&String) -> &str>;

fn doc<'a>(lines: &'a [String]) -> impl FnMut(usize) -> Lines<'a> + 'a {
    move |i| lines[i..].iter().map(String::as_str as fn(&String) -> &str)
}

fn all_tokens(h: &mut Highlighter, lines: &[String]) -> Vec<Vec<Token>> {
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut t = Vec::new();
            assert!(h.tokens(i, l, &mut t), "line {i} is not final after a full update");
            t
        })
        .collect()
}

/// Random line edits with updates of random budgets in between: at the
/// end the incremental highlighter gives the tokens of a new one.
#[test]
#[ignore = "bug: incremental highlight keeps stale lines after an edit inside a half-done pass"]
fn fuzz_incremental_highlight_equals_full() {
    incremental(true);
}

/// The same with whole updates only (no budget): this is right.
#[test]
fn fuzz_incremental_highlight_whole_updates() {
    incremental(false);
}

/// `partial`: updates stop early (a budget of lines, or only the first lines).
fn incremental(partial: bool) {
    fuzz(0..3000, move |seed| {
        let mut r = Rng::new(seed);
        let name = r.pick(BUILTIN).0;
        let g = grammar(name).unwrap();
        let mut lines: Vec<String> = (0..1 + r.below(30)).map(|_| line(&mut r)).collect();
        let mut h = Highlighter::new(g.clone(), lines.len());
        for step in 0..40 {
            match r.below(5) {
                0 | 1 => {
                    // replace `removed` lines at `first` with `inserted` new ones
                    let first = r.below(lines.len());
                    let removed = 1 + r.below((lines.len() - first).min(4));
                    let inserted = 1 + r.below(4);
                    let new: Vec<String> = (0..inserted).map(|_| line(&mut r)).collect();
                    lines.splice(first..first + removed, new);
                    h.edit(first, removed, inserted);
                }
                2 => {
                    let upto = if partial { r.below(lines.len() + 2) } else { lines.len() };
                    let budget = if partial { *r.pick(&[0usize, 1, 2, 5, usize::MAX]) } else { usize::MAX };
                    h.update(upto, budget, doc(&lines));
                }
                3 => {
                    // what a view does: read tokens of some line (maybe a guess)
                    let i = r.below(lines.len());
                    let mut t = Vec::new();
                    h.tokens(i, &lines[i], &mut t);
                    tokens_ok(&lines[i], &t);
                }
                _ => {
                    assert_eq!(h.line_count(), lines.len(), "{name} seed {seed} step {step}");
                    assert!(h.update(lines.len(), usize::MAX, doc(&lines)));
                    assert!(h.is_done());
                    let mut fresh = Highlighter::new(g.clone(), lines.len());
                    assert!(fresh.update(lines.len(), usize::MAX, doc(&lines)));
                    let (a, b) = (all_tokens(&mut h, &lines), all_tokens(&mut fresh, &lines));
                    for i in 0..lines.len() {
                        assert_eq!(a[i], b[i], "{name} seed {seed} step {step}: line {i} {:?} differs from a full highlight", lines[i]);
                    }
                }
            }
        }
    });
}

/// Bug candidate, by hand: an edit opens a block comment; an update with a
/// small budget (the view's lines only) does a few lines; then a second
/// edit lands inside the part already done and keeps its end state. The
/// highlighter then takes all lines up to its frontier as right, but the
/// lines after the first update's stop were never done again.
#[test]
#[ignore = "bug: incremental highlight keeps stale lines after an edit inside a half-done pass"]
fn edit_inside_a_half_done_pass() {
    let g = grammar("rust").unwrap();
    let mut lines: Vec<String> = (0..100).map(|i| format!("let x{i} = {i};")).collect();
    let mut h = Highlighter::new(g.clone(), lines.len());
    assert!(h.update(100, usize::MAX, doc(&lines)));
    // open a block comment in line 10; only 3 lines are done again
    lines[10] = "/* open".into();
    h.edit(10, 1, 1);
    h.update(100, 3, doc(&lines));
    // type in line 11 (inside the comment now)
    lines[11].push('x');
    h.edit(11, 1, 1);
    assert!(h.update(100, usize::MAX, doc(&lines)));
    let mut fresh = Highlighter::new(g, lines.len());
    assert!(fresh.update(100, usize::MAX, doc(&lines)));
    let (a, b) = (all_tokens(&mut h, &lines), all_tokens(&mut fresh, &lines));
    for i in 0..lines.len() {
        assert_eq!(a[i], b[i], "line {i} {:?} differs from a full highlight", lines[i]);
    }
}

const PATTERN_PARTS: &[&str] = &[
    "a", "b", "é", ".", "\\w", "\\d", "\\s", "\\W", "\\b", "\\B", "^", "$", "[a-z]", "[^a]", "[é-ü]", "[^\\w]", "(", ")", "(?:", "|", "*", "+", "?", "*?", "+?", "{2}", "{1,3}", "{0}", "{2,}", "\\u{1F600}", "\\x41", "\\.", "ß", "İ", "K",
    "\\n", "[]", "[^]", "{", "}", "\\", "\u{0301}", "{1000}", "{99999999999}", "(?", "[a-", "\\u{110000}", "\\u{D800}", "\\xZZ",
];
const HAY: &[&str] = &["a", "b", "ab", "é", "ü", " ", "\n", "A", "B", "1", "_", "\u{1F600}", "\u{0301}", "ß", "ẞ", "İ", "i", "K", "k", "\u{212A}", ".", "aaa", "\u{0}", "\u{FFFF}", "\u{10FFFF}", "ſ", "s", "S"];

fn hay(r: &mut Rng) -> String {
    (0..r.below(12)).map(|_| *r.pick(HAY)).collect()
}

/// Random patterns: compiling never panics; matches are on character
/// boundaries and inside the text; the DFA and the VM agree on whether
/// there is a match; `find_iter` ends; groups are inside group 0.
#[test]
fn fuzz_regex() {
    fuzz(0..6000, |seed| {
        let mut r = Rng::new(seed);
        let pat: String = (0..1 + r.below(7)).map(|_| *r.pick(PATTERN_PARTS)).collect();
        let opts = Options { case_insensitive: r.below(2) == 0 };
        let Ok(re) = Regex::with_options(&pat, opts) else { return };
        let mut cache = Cache::new();
        for _ in 0..6 {
            let t = hay(&mut r);
            let found = re.find(&t);
            assert_eq!(re.is_match(&t), found.is_some(), "/{pat}/ on {t:?}: the DFA and the VM do not agree");
            if let Some(c) = re.captures(&t) {
                let (a, b) = c.get(0).unwrap();
                assert_eq!(Some((a, b)), found);
                assert!(a <= b && b <= t.len() && t.is_char_boundary(a) && t.is_char_boundary(b), "/{pat}/ on {t:?}: match {a}..{b}");
                for i in 1..c.len() {
                    if let Some((x, y)) = c.get(i) {
                        assert!(a <= x && x <= y && y <= b && t.is_char_boundary(x) && t.is_char_boundary(y), "/{pat}/ on {t:?}: group {i} {x}..{y} outside {a}..{b}");
                    }
                }
            }
            let mut n = 0;
            let mut last = 0;
            for (a, b) in re.find_iter(&mut cache, &t) {
                assert!(a >= last && a <= b && b <= t.len(), "/{pat}/ on {t:?}: {a}..{b} after {last}");
                last = b;
                n += 1;
                assert!(n <= t.len() + 2, "/{pat}/ on {t:?}: find_iter does not end");
            }
            let _ = re.replace_all(&t, *r.pick(&["", "$0", "$1$2", "${1}", "${", "$", "$$", "${x}", "$9", "é$0é"]));
            // from every character boundary
            for at in (0..=t.len()).filter(|&i| t.is_char_boundary(i)) {
                if let Some((a, b)) = re.find_at(&mut cache, &t, at) {
                    assert!(a >= at && a <= b && b <= t.len() && t.is_char_boundary(a) && t.is_char_boundary(b), "/{pat}/ on {t:?} from {at}: {a}..{b}");
                }
            }
        }
    });
}

/// A plain-text search without case (the editor's default find) finds
/// what a lower-case compare finds, for ASCII.
#[test]
fn fuzz_literal_search_ignores_case() {
    fuzz(0..2000, |seed| {
        let mut r = Rng::new(seed);
        let alphabet = ["a", "A", "b", "B", ".", "(", " ", "é", "É"];
        let needle: String = (0..1 + r.below(3)).map(|_| *r.pick(&alphabet[..7])).collect();
        let text: String = (0..r.below(12)).map(|_| *r.pick(&alphabet)).collect();
        let re = Regex::literal(&needle, Options { case_insensitive: true });
        let want = text.to_ascii_lowercase().find(&needle.to_ascii_lowercase());
        assert_eq!(re.find(&text).map(|m| m.0), want, "{needle:?} in {text:?}");
        let re = Regex::literal(&needle, Options { case_insensitive: false });
        assert_eq!(re.find(&text).map(|m| m.0), text.find(&needle), "{needle:?} in {text:?} with case");
    });
}

/// Patterns that are costly for engines that backtrack or that build big
/// automata: they must end fast or be refused.
#[test]
fn regex_hard_patterns_end() {
    let start = std::time::Instant::now();
    let a50 = "a".repeat(50);
    for (pat, text) in [
        ("(a*)*b", a50.as_str()),
        ("(a|aa)+$", a50.as_str()),
        ("(a?){50}a{50}", a50.as_str()),
        ("(.*a){20}", a50.as_str()),
        ("[ab]*a[ab]{18}", "abababababababababababababababababababababab"),
        ("((((((((((a{9}){9}){9}){9}){9}){9}){9}){9}){9}){9})", "a"),
        ("(?:(?:(?:(?:a{50}){50}){50}){50})", "a"),
        ("\\b(?:\\w+\\s?)+$", "aaa bbb ccc ddd eee fff ggg hhh iii jjj kkk lll mmm nnn ooo ppp!"),
    ] {
        if let Ok(re) = Regex::new(pat) {
            let _ = re.find(text);
            let _ = re.is_match(text);
        }
    }
    assert!(start.elapsed().as_secs() < 60, "took {:?}", start.elapsed());
}

/// Run `f` on a thread with the stack of a main thread (8 MB).
fn on_main_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join().unwrap();
}

/// Groups nested 1000 deep compile (or are refused).
#[test]
fn regex_nested_groups_1000() {
    on_main_stack(|| {
        let pat = format!("{}a{}", "(".repeat(1000), ")".repeat(1000));
        let _ = Regex::new(&pat).map(|re| re.is_match("a"));
    });
}

/// Run the test `name` of this test program in a child process with
/// `BH_CHILD` set. A stack overflow ends the child, not this run. Returns
/// how the child ended and the last lines it wrote.
fn child(name: &str) -> (bool, String) {
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", name, "--include-ignored", "--nocapture", "--test-threads=1"]).env("BH_CHILD", "1").output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect();
    (out.status.success(), format!("{:?}: {}", out.status, tail.into_iter().rev().collect::<Vec<_>>().join(" | ")))
}

fn is_child() -> bool {
    std::env::var_os("BH_CHILD").is_some()
}

/// Bug: the pattern parser is recursive with no depth limit. A pattern
/// of many `(` (pasted into the editor's find field with regex on, or in
/// a grammar file) overflows the stack: the process aborts. The pattern
/// runs in a child process (`child_regex_nested_groups`).
#[test]
#[ignore = "bug: deeply nested regex groups overflow the stack"]
fn regex_nested_groups_overflow_the_stack() {
    let (ok, how) = child("child_regex_nested_groups");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of regex_nested_groups_overflow_the_stack"]
fn child_regex_nested_groups() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for depth in [2_000usize, 5_000, 20_000, 200_000] {
            eprintln!("{depth} levels of groups");
            let pat = format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
            let _ = Regex::new(&pat).map(|re| re.is_match("a"));
        }
    });
}

/// The same question for repeats: `a****...` nests one node per `*`.
#[test]
#[ignore = "bug: deeply nested regex groups overflow the stack"]
fn regex_nested_repeats_overflow_the_stack() {
    let (ok, how) = child("child_regex_nested_repeats");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of regex_nested_repeats_overflow_the_stack"]
fn child_regex_nested_repeats() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for depth in [2_000usize, 5_000, 20_000, 200_000] {
            eprintln!("{depth} repeats");
            let pat = format!("a{}", "?".repeat(depth));
            let _ = Regex::new(&pat).map(|re| re.is_match("a"));
        }
    });
}
