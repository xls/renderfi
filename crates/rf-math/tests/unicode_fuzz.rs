//! Random Unicode text through the TeX and MathML parsers: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.

use rf_math::{mathml, speak, tex};
use rf_util::Rng;

const WORDS: &[&str] = &["\\frac", "{", "}", "^", "_", "\\sqrt", "\\text{", "\\left(", "\\right)", "\\begin{matrix}", "\\end{matrix}", "&", "\\\\", "%", "\\color{", "<mi>", "</mi>", "<mrow>", "</mrow>", "<mo>", "&amp;", "&#x", "<math display=\"block\">", "<msqrt>", "</msqrt>"];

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
            for node in [tex::parse(&s).ok(), mathml::parse(&s).ok()].into_iter().flatten() {
                let _ = speak(&node);
                let _ = mathml::write(&node, true);
            }
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?} (offset {at})"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
