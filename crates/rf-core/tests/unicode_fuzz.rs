//! Random Unicode text through the value parsers of styles: no input may panic.
//! The text has characters of 2 to 4 bytes, combining marks, joined emoji
//! and right to left text (`rf_util::Rng::unicode`), mixed with the words
//! the code knows, so byte offsets land inside characters.

use rf_util::Rng;

const WORDS: &[&str] = &["calc(", "min(", "clamp(", "var(--", "rgb(", "#", "color-mix(in srgb, ", "10px", "50%", "1e39", "NaN", "inf", "-", "+ ", "* ", "/ ", "(", ")", ",", "blur(", "drop-shadow(", "circle(", "inset(", "polygon(", "path(\"", "at ", "round ", "url(", "linear-gradient(", "rotate(", "translate(", "matrix3d(", "deg", "inset ", "\"wght\" ", "x mandatory", "center"];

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
            let _ = rf_core::Length::parse(&s);
            let _ = rf_core::value::parse_color(&s);
            let _ = rf_core::value::parse_edges(&s);
            let _ = rf_core::style::TransformList::parse(&s);
            let _ = rf_core::style::TransformOrigin::parse(&s);
            let _ = rf_core::style::parse_tag_settings(&s);
            let _ = rf_core::style::parse_perspective(&s);
            let _ = rf_core::effects::FilterList::parse(&s);
            let _ = rf_core::effects::Blend::parse(&s);
            let _ = rf_core::effects::MaskImage::parse(&s);
            let _ = rf_core::effects::ClipPath::parse(&s);
            let _ = rf_core::deco::Shadow::parse_list(&s);
            let _ = rf_core::deco::TextShadows::parse(&s, 0xFF00_0000);
            let _ = rf_core::deco::Line::parse(&s);
            let _ = rf_core::deco::parse_corner_len(&s);
            let _ = rf_core::deco::BgBox::parse_list(&s, true);
            let _ = rf_core::deco::parse_size(&s);
            let _ = rf_core::deco::parse_position(&s);
            let _ = rf_core::deco::parse_repeat(&s);
            let _ = rf_core::deco::parse_layers(&s, &s, &s, &s);
        });
        if run.is_err() {
            failed.push(format!("seed {seed}: {s:?}"));
        }
    }
    assert!(failed.is_empty(), "{} texts panic, the first:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}
