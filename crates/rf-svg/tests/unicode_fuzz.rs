//! Random Unicode text through the SVG parsers: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.


use rf_util::Rng;

const WORDS: &[&str] = &["<svg ", "<svg width=\"10\" height=\"10\">", "</svg>", "<rect ", "<path d=\"", "M0 0L", "<text>", "</text>", "<style>", "</style>", "fill=\"", "style=\"", "url(#", "rgb(", "transform=\"", "translate(", "\"", "/>", ">", "&amp;", "&#x", "<![CDATA[", "]]>", "<!--", "-->", "var(--", "preserveAspectRatio=\"x"];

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
            let _ = rf_svg::parse(&s);
            let _ = rf_svg::parse_path(&s);
            let _ = rf_svg::parse_color(&s);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?} (offset {at})"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
