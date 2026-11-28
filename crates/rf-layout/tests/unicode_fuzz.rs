//! Random Unicode text through the grid text parsers: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.

use rf_util::Rng;

const WORDS: &[&str] = &["repeat(", "auto-fill, ", "minmax(", "fit-content(", "1fr", "10px", "50%", "auto", "[", "]", "(", ")", ",", "/", "span ", "2", "-1", "\"", "'", ".", "min-content", "subgrid"];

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
            let _ = rf_layout::parse_tracks(&s);
            let _ = rf_layout::parse_track_list(&s);
            let _ = rf_layout::parse_areas(&s);
            let _ = rf_layout::parse_track(&s);
            let _ = rf_layout::parse_placement(&s);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?}"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
