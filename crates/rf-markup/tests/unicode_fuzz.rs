//! Random Unicode text through every parser of this crate: no input may
//! panic. The text has characters of 2 to 4 bytes, combining marks, joined
//! emoji and right to left text (`rf_util::Rng::unicode`), mixed with the
//! words the parsers know, so byte offsets land inside characters.

use rf_markup::{content_text, parse_declarations, parse_document, parse_media_query, parse_selectors, parse_stylesheet_partial};
use rf_util::Rng;

const WORDS: &[&str] = &[
    ":nth-child(",
    ":lang(",
    ":not(",
    ":is(",
    ":has(",
    " of ",
    "attr(",
    "content:",
    "url(",
    "var(--",
    "calc(",
    "@media ",
    "@supports ",
    "@container ",
    "@import ",
    "@layer ",
    "{",
    "}",
    ";",
    ":",
    "<box ",
    "<style>",
    "</style>",
    "style=\"",
    "lang=\"",
    "&",
    "!important",
    "/*",
    "*/",
    "\\",
    "2n+1",
    "color-mix(in srgb, ",
    "linear-gradient(",
];

fn text(r: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..r.below(8) {
        if r.one_in(2) {
            s.push_str(r.pick(WORDS));
        } else {
            s.push_str(&r.unicode(3));
        }
    }
    s
}

#[test]
fn random_unicode_never_panics_a_parser() {
    let mut failed = Vec::new();
    for seed in 1..=20_000u64 {
        let mut r = Rng::new(seed);
        let s = text(&mut r);
        let run = std::panic::catch_unwind(|| {
            drop(parse_stylesheet_partial(&s));
            drop(parse_selectors(&s));
            drop(parse_declarations(&s));
            drop(parse_media_query(&s));
            drop(content_text(&s, &|name| Some(name.to_string())));
            drop(parse_document(&s));
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?}"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic a parser, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
