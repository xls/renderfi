//! Random Unicode text through the Markdown parsers: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji,
//! right to left text and Unicode spaces (`rf_util::Rng::unicode`), mixed
//! with the marks of Markdown, so byte offsets land inside characters.

use rf_markdown::{inline, parse, to_html};
use rf_util::Rng;

const MARKS: &[&str] = &["- ", "1. ", "> ", "# ", "    ", "```", "$$", "&", "&amp;", "&#x", "[", "](", ")", "**", "_", "`", "|", "---", "\n", "\n\n", "<", "http://", "![", "- [ ] ", "\\"];

#[test]
fn random_unicode_never_panics_the_parser() {
    let mut failed = Vec::new();
    for seed in 1..=20_000u64 {
        let mut r = Rng::new(seed);
        let mut s = String::new();
        for _ in 0..r.below(10) {
            if r.one_in(2) {
                s.push_str(r.pick(MARKS));
            } else {
                s.push_str(&r.unicode(4));
            }
        }
        let run = std::panic::catch_unwind(|| {
            let _ = to_html(&parse(&s));
            let _ = inline::parse(&s);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?}"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic the parser, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
