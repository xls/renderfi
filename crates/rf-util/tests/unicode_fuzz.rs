//! Random Unicode text through the parsers of this crate (JSON, URI
//! lists, the nesting check): no input may panic.

use rf_util::{Json, Rng};

const WORDS: &[&str] = &["{", "}", "[", "]", "\"", ":", ",", "\\u", "\\ud83d", "\\", "-1", "1e9", "true", "null", "file://", "file:///", "%", "%e", "%C3%A9", "\r\n", "#", "/c:/"];

#[test]
fn random_unicode_never_panics_a_parser() {
    let mut failed = Vec::new();
    for seed in 1..=20_000u64 {
        let mut r = Rng::new(seed);
        let mut s = String::new();
        for _ in 0..r.below(10) {
            if r.one_in(2) {
                s.push_str(r.pick(WORDS));
            } else {
                s.push_str(&r.unicode(3));
            }
        }
        let run = std::panic::catch_unwind(|| {
            if let Ok(v) = Json::parse(&s) {
                let _ = v.pretty();
            }
            let _ = rf_util::uri::parse_uri_list(&s);
            let _ = rf_util::uri::uri_list_paths(&s);
            let _ = rf_util::uri::file_uri_to_path(&s);
            let _ = rf_util::uri::same_mime(&s, "text/plain");
            let _ = rf_util::text::nested_deeper_than(&s, 2);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?}"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic a parser, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
