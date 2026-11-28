//! Random Unicode text through the cluster and word functions: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.

use rf_text::{grapheme, words};
use rf_util::Rng;

const WORDS: &[&str] = &["word ", "_", ".", " ", "\n"];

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
            // any byte offset: past the end and inside a character too
            let _ = grapheme::graphemes(&s).count();
            let _ = (grapheme::next_boundary(&s, at), grapheme::prev_boundary(&s, at), grapheme::is_boundary(&s, at), grapheme::floor_boundary(&s, at));
            let _ = (words::prev(&s, at), words::next(&s, at), words::prev_word(&s, at), words::next_word(&s, at), words::word_at(&s, at));
            let _ = grapheme::is_emoji_cluster(&s);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?} (offset {at})"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
