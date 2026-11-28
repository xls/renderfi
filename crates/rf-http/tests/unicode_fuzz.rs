//! Random Unicode text through the URL code: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.

use rf_util::Rng;

const WORDS: &[&str] = &["http://", "https://", "file://", "//", "/", "..", "./", "?", "#", "@", ":", ":80", "[::1]", "%", "%C3%A9", "%e", "localhost", "127.0.0.1", "0x7f.1", "data:", "xn--"];

#[test]
fn random_unicode_never_panics() {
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
            let _ = rf_http::parse_url(&s);
            let _ = rf_http::join(&s, &s);
            let _ = rf_http::join("https://example.org/a/b?c#d", &s);
            let _ = rf_http::origin(&s);
            let _ = rf_http::is_private_host(&s);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?}"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
