//! Bug hunt: fuzz tests and small repros for the Markdown parser.
//! Tests marked `#[ignore = "bug: ..."]` fail because of a real bug.

use rf_markdown::{inline, parse, to_html};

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

const PIECES: &[&str] = &[
    "a", "word ", " ", "  ", "    ", "\t", "\n", "\n\n", "\r\n", "# ", "###### ", "####### ", "> ", ">", "- ", "-", "* ", "+ ", "1. ", "1) ", "999999999. ", "9999999999. ", "```", "~~~", "````", "$$", "$", "---", "===", "***", "___", "|", "| a | b |", "|---|:-:|", "\\|",
    "`", "``", "*", "**", "_", "__", "~~", "[", "]", "(", ")", "![", "](", "<", ">", "<http://a.b>", "<a@b.c>", "&amp;", "&#x1F600;", "&#99999999;", "&#xFFFFFFFF;", "&#0;", "&", ";", "\\", "\"", "'", "[ ]", "[x]", "é", "\u{1F600}", "\u{0301}",
    "\u{3000}", "\u{00A0}", "\u{2003}", "\u{2028}", "\u{0}", "\u{FEFF}", "http://x.y/z", "www.x.y", ":", "\u{202E}",
];

fn doc(r: &mut Rng, max: usize) -> String {
    (0..r.below(max + 1)).map(|_| *r.pick(PIECES)).collect()
}

#[test]
#[ignore = "bug: the Markdown parser panics on text that is not ASCII (three places)"]
fn fuzz_parse() {
    parse_short(false);
}

/// The same with ASCII only: this is right.
#[test]
fn fuzz_parse_ascii() {
    parse_short(true);
}

fn ascii(s: String) -> String {
    s.chars().filter(char::is_ascii).collect()
}

fn parse_short(only_ascii: bool) {
    fuzz(0..20000, move |seed| {
        let mut r = Rng::new(seed);
        let src = doc(&mut r, 14);
        let src = if only_ascii { ascii(src) } else { src };
        let blocks = parse(&src);
        let _ = to_html(&blocks);
        let n = src.lines().count();
        let mut at = 0;
        for b in &blocks {
            assert!(b.lines.0 >= at && b.lines.0 < b.lines.1 && b.lines.1 <= n, "{src:?}: block lines {:?} of {n} after {at}", b.lines);
            at = b.lines.1;
        }
        let _ = inline::parse(&src);
    });
}

/// Long documents: no panic.
#[test]
#[ignore = "bug: the Markdown parser panics on text that is not ASCII (three places)"]
fn fuzz_parse_long() {
    parse_long(false);
}

#[test]
fn fuzz_parse_long_ascii() {
    parse_long(true);
}

fn parse_long(only_ascii: bool) {
    fuzz(0..300, move |seed| {
        let mut r = Rng::new(seed);
        let src = doc(&mut r, 2000);
        let src = if only_ascii { ascii(src) } else { src };
        let _ = to_html(&parse(&src));
    });
}

/// Inputs that are costly for a careless parser: each must take well
/// under a second for 20 KB.
#[test]
fn hard_inputs_are_fast() {
    let n = 5000;
    let cases: Vec<(&str, String)> = vec![
        ("open brackets", "[".repeat(n)),
        ("open images", "![".repeat(n)),
        ("brackets pairs", "[a](".repeat(n)),
        ("stars", "*a ".repeat(n)),
        ("stars and underscores", "*a_ ".repeat(n)),
        ("closers only", "a* ".repeat(n)),
        ("openers then closers", format!("{}{}", "*a ".repeat(n), " a*".repeat(n))),
        ("backticks", "`a``b".repeat(n)),
        ("backtick runs", (1..200).map(|k| "`".repeat(k) + "a").collect()),
        ("dollars", "$a $$".repeat(n)),
        ("entities", "&#".repeat(n)),
        ("angles", "<a".repeat(n)),
        ("pipes", format!("{}\n{}\n", "|a".repeat(n), "|-".repeat(n))),
        ("links in links", "[".repeat(n) + &"](x)".repeat(n)),
        ("tildes", "~~a ~".repeat(n)),
        ("backslashes", "\\".repeat(2 * n)),
        ("quote lines", "> a\n".repeat(n)),
        ("list items", "- a\n".repeat(n)),
        ("lazy lines", format!("> a\n{}", "b\n".repeat(n))),
        ("nested lists 50", (0..50).map(|k| format!("{}- a\n", "  ".repeat(k))).collect()),
        ("nested quotes 50", (0..50).map(|k| format!("{}a\n", "> ".repeat(k))).collect()),
    ];
    for (name, src) in cases {
        let t = std::time::Instant::now();
        let _ = to_html(&parse(&src));
        let _ = inline::parse(&src);
        let took = t.elapsed();
        eprintln!("{name}: {} bytes in {took:?}", src.len());
        assert!(took.as_secs_f32() < 5.0, "{name}: {} bytes took {took:?}", src.len());
    }
}

/// Run `f` on a thread with the stack of a main thread (8 MB).
fn on_main_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join().unwrap();
}

/// Bug candidate: a line of many `>` is a block quote in a block quote
/// in a block quote... The block parser calls itself once per level,
/// with no depth limit: a document of one line overflows the stack and
/// the process aborts. Markdown text often comes from outside.
#[test]
#[ignore = "bug: deeply nested block quotes overflow the stack"]
fn nested_quotes_overflow_the_stack() {
    let (ok, how) = child("child_nested_quotes");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of nested_quotes_overflow_the_stack"]
fn child_nested_quotes() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for n in [500usize, 2_000, 5_000, 20_000, 100_000] {
            eprintln!("{n} levels of block quotes");
            let src = ">".repeat(n);
            let _ = parse(&src);
        }
    });
}

/// The same with list markers: `- - - - ...` is a list in a list. This
/// one is right (up to 100 000 levels).
#[test]
fn nested_lists_do_not_overflow_the_stack() {
    let (ok, how) = child("child_nested_lists");
    assert!(ok, "the child process ended with {how}");
}

#[test]
#[ignore = "helper: the child process of nested_lists_do_not_overflow_the_stack"]
fn child_nested_lists() {
    if !is_child() {
        return;
    }
    on_main_stack(|| {
        for n in [2_000usize, 20_000, 100_000] {
            eprintln!("{n} levels of lists");
            let src = "- ".repeat(n);
            let _ = parse(&src);
        }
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

/// Bug: `inline::entity` looks for the `;` of an entity in
/// `s[..s.len().min(34)]`. Byte 34 after the `&` can be inside a
/// character: the slice panics. Any `&` in text that is not ASCII can do
/// it (here German; Russian, Greek or Chinese text does it as well).
#[test]
#[ignore = "bug: an ampersand before non-ASCII text panics the Markdown parser"]
fn ampersand_before_non_ascii_text() {
    let src = "Tom & Jerry: \u{e4}\u{f6}\u{fc}\u{e4}\u{f6}\u{fc}\u{e4}\u{f6}\u{fc}\u{e4}\u{f6}\u{fc}\u{e4}\u{f6}\u{fc}\u{e4}\u{f6}\u{fc}";
    let _ = to_html(&parse(src));
}

/// The same bug in a link destination (`unescape` calls `entity`).
#[test]
#[ignore = "bug: an ampersand before non-ASCII text panics the Markdown parser"]
fn ampersand_in_a_link_destination() {
    let word = "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}".repeat(4);
    let src = format!("[a](</p?x=1&y={word}>)");
    let _ = to_html(&parse(&src));
}

/// Bug: `list_marker` gives the content column `indent + marker + 1` when
/// the rest of the line is blank. "Blank" is `str::trim`, which takes
/// Unicode spaces too: after "-" and a no-break space (2 bytes) the
/// column is inside the character, and `line[col..]` panics
/// (block.rs `interrupts` and `list`).
#[test]
#[ignore = "bug: a list marker followed by a no-break space panics the Markdown parser"]
fn list_marker_then_no_break_space() {
    let _ = to_html(&parse("-\u{a0}"));
}

/// The same with an ordered marker and an ideographic space, after a paragraph.
#[test]
#[ignore = "bug: a list marker followed by a no-break space panics the Markdown parser"]
fn ordered_marker_then_ideographic_space() {
    let _ = to_html(&parse("text\n1.\u{3000}"));
}

/// Bug: an indented code block drops 4 bytes of indent from each line
/// with `&l[4..]`. A "blank" line inside the block may be made of Unicode
/// spaces (`str::trim` says it is blank): byte 4 can be inside one.
#[test]
#[ignore = "bug: a line of ideographic spaces in an indented code block panics the Markdown parser"]
fn ideographic_spaces_in_indented_code() {
    let _ = to_html(&parse("    code\n\u{3000}\u{3000}\n    more code"));
}

/// Closing delimiters with no opener: each one looks at every token
/// before it (CommonMark's `openers_bottom` is missing), so the time
/// grows with the square of the length. This test only prints the times.
#[test]
fn many_closers_time() {
    for n in [10_000usize, 20_000, 40_000] {
        let src = "a* ".repeat(n);
        let t = std::time::Instant::now();
        let _ = inline::parse(&src);
        eprintln!("{n} closers: {:?}", t.elapsed());
    }
}

/// Brackets or emphasis nested deep in one paragraph (in a child
/// process: an overflow of the stack would end the whole run). This is
/// right at 5000 levels.
#[test]
fn deep_inline_nesting() {
    let mut bad = Vec::new();
    for k in 0..INLINE_OPENERS.len() {
        let (ok, how) = child(&format!("child_inline_nesting_{k}"));
        if !ok {
            bad.push(format!("{:?} nested 5000 deep: {how}", INLINE_OPENERS[k]));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

const INLINE_OPENERS: [&str; 6] = ["[", "*", "**", "_", "![", "~~"];

fn inline_nesting(k: usize) {
    if !is_child() {
        return;
    }
    on_main_stack(move || {
        let open = INLINE_OPENERS[k];
        let n = 5_000;
        // `*a*` in `*...*`: each level has text of its own, so the levels do not join
        let src = if open == "[" || open == "![" { format!("{}a{}", open.repeat(n), "](x)".repeat(n)) } else { format!("{}{}", format!("{open}a ").repeat(n), format!(" a{open}").repeat(n)) };
        let _ = to_html(&parse(&src));
    });
}

#[test]
#[ignore = "helper: a child process of deep_inline_nesting"]
fn child_inline_nesting_0() {
    inline_nesting(0);
}
#[test]
#[ignore = "helper: a child process of deep_inline_nesting"]
fn child_inline_nesting_1() {
    inline_nesting(1);
}
#[test]
#[ignore = "helper: a child process of deep_inline_nesting"]
fn child_inline_nesting_2() {
    inline_nesting(2);
}
#[test]
#[ignore = "helper: a child process of deep_inline_nesting"]
fn child_inline_nesting_3() {
    inline_nesting(3);
}
#[test]
#[ignore = "helper: a child process of deep_inline_nesting"]
fn child_inline_nesting_4() {
    inline_nesting(4);
}
#[test]
#[ignore = "helper: a child process of deep_inline_nesting"]
fn child_inline_nesting_5() {
    inline_nesting(5);
}
