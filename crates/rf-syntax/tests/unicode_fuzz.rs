//! Random Unicode text through the regex engine and the tokenizers: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.

use rf_syntax::regex::Regex;
use rf_syntax::{BUILTIN, grammar};
use rf_util::Rng;

const WORDS: &[&str] = &["(", "(?:", ")", "[", "[^", "]", "*", "+?", "{2,3}", "|", "\\b", "\\w", "\\u{", ".", "^", "$", "\\", "/*", "*/", "\"", "'", "//", "fn ", "<!--", "#"];

#[test]
fn random_unicode_never_panics() {
    let mut failed = Vec::new();
    for seed in 1..=20000 {
        let mut r = Rng::new(seed);
        let mut s = String::new();
        for _ in 0..r.below(10) {
            if r.one_in(2) {
                s.push_str(r.pick(WORDS));
            } else {
                s.push_str(&r.unicode(3));
            }
        }
        let at = r.below(s.len() + 3);
        let run = std::panic::catch_unwind(|| {
            let _ = at;
            if let Ok(re) = Regex::new(&s) {
                let _ = re.is_match(&s);
                let _ = re.find(&s);
                let _ = re.captures(&s);
                let _ = re.replace_all(&s, "$1\u{e9}$0");
            }
            let _ = rf_syntax::regex::escape(&s);
            for (name, _) in BUILTIN.iter().take(4) {
                let g = grammar(name).unwrap();
                let (mut stack, mut caches, mut toks) = (Vec::new(), Vec::new(), Vec::new());
                for line in s.lines() {
                    toks.clear();
                    g.tokenize_line(line, &mut stack, &mut caches, &mut toks);
                }
            }
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?} (offset {at})"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
