//! OpenType features asked for by tag (`Features::extra`, CSS
//! `font-feature-settings` and the `font-variant-*` properties): single,
//! alternate and ligature lookups, and contextual and chained contextual
//! ones with their nested lookups. The built-in Noto Sans has `onum`,
//! `zero`, `sups`, `subs`, `frac` (chained contextual), `ordn`, `salt`,
//! `aalt` (alternates) and stylistic sets.

mod common;
use common::*;
use rf_text::*;

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    fc.add(regular());
    fc
}

fn glyphs(fc: &FontCollection, text: &str, tags: &[(&[u8; 4], u16)]) -> Vec<u16> {
    let mut f = Features::default();
    for (t, v) in tags {
        f.extra.set(**t, *v);
    }
    let style = TextStyle { size: 20.0, ..TextStyle::default() };
    let l = layout_with_features(fc, &[Span { text, style }], &LayoutOptions::default(), &f);
    l.glyphs.iter().filter(|g| g.cluster < text.len()).map(|g| g.glyph.0).collect()
}

#[test]
fn single_substitutions_by_tag() {
    let fc = coll();
    let plain = glyphs(&fc, "0123", &[]);
    let old = glyphs(&fc, "0123", &[(b"onum", 1)]);
    assert_ne!(plain, old, "old style digits");
    assert_eq!(glyphs(&fc, "0123", &[(b"onum", 0)]), plain, "a value of 0 is off");
    let zero = glyphs(&fc, "0123", &[(b"zero", 1)]);
    assert_ne!(zero[0], plain[0]);
    assert_eq!(zero[1..], plain[1..], "only the zero changes");
    let sup = glyphs(&fc, "x2", &[(b"sups", 1)]);
    let sub = glyphs(&fc, "x2", &[(b"subs", 1)]);
    let p2 = glyphs(&fc, "x2", &[]);
    assert_ne!(sup[1], p2[1]);
    assert_ne!(sub[1], p2[1]);
    assert_ne!(sup[1], sub[1]);
    // a feature the font does not have changes nothing
    assert_eq!(glyphs(&fc, "0123", &[(b"xyzw", 1)]), plain);
}

#[test]
fn alternates_are_picked_by_the_value() {
    let fc = coll();
    let text = "a";
    let plain = glyphs(&fc, text, &[]);
    let first = glyphs(&fc, text, &[(b"aalt", 1)]);
    assert_ne!(first, plain, "aalt 1 is the first alternate");
    let second = glyphs(&fc, text, &[(b"aalt", 2)]);
    // (a value past the alternates the glyph has changes nothing)
    let far = glyphs(&fc, text, &[(b"aalt", 999)]);
    assert_eq!(far, plain);
    assert!(second == plain || second != first, "{second:?} {first:?}");
}

#[test]
fn chained_contextual_lookups() {
    let fc = coll();
    // frac: the digits before the slash become numerators, the ones after
    // it denominators, the slash a fraction slash
    let plain = glyphs(&fc, "1/2", &[]);
    let frac = glyphs(&fc, "1/2", &[(b"frac", 1)]);
    assert_eq!(frac.len(), 3);
    assert!(frac.iter().zip(&plain).all(|(a, b)| a != b), "{frac:?} {plain:?}");
    assert_ne!(frac[0], frac[2], "a numerator and a denominator");
    let numr = glyphs(&fc, "1", &[(b"numr", 1)]);
    assert_eq!(frac[0], numr[0]);
    // ordinals: a and o after a digit become the ordinal signs (ª, º);
    // the same letters alone do not change
    let o = glyphs(&fc, "1ao", &[(b"ordn", 1)]);
    let p = glyphs(&fc, "1ao", &[]);
    assert_ne!(o[1..], p[1..], "{o:?} {p:?}");
    assert_eq!(glyphs(&fc, "ao", &[(b"ordn", 1)]), glyphs(&fc, "ao", &[]));
}

#[test]
fn features_mix_with_the_ligatures_and_survive_shaping_once() {
    let fc = coll();
    let text = "fi 10";
    let both = glyphs(&fc, text, &[(b"onum", 1)]);
    let plain = glyphs(&fc, text, &[]);
    // (the ligature fi is still made)
    assert_eq!(both[0], plain[0]);
    assert_ne!(both[3..], plain[3..]);
    // shaped once, laid out for two widths: the same glyphs
    let mut f = Features::default();
    f.extra.set(*b"onum", 1);
    let style = TextStyle { size: 20.0, ..TextStyle::default() };
    let shaped = shape(&fc, &[Span { text, style }], &[], &LayoutOptions::default(), &f);
    let a = shaped.layout(&fc, &LayoutOptions { max_width: Some(15.0), ..Default::default() });
    let b = layout_with_features(&fc, &[Span { text, style }], &LayoutOptions { max_width: Some(15.0), ..Default::default() }, &f);
    assert_eq!(a.glyphs, b.glyphs);
    // a list holds 16 features; a later value of a tag wins
    let mut l = FeatureList::default();
    for i in 0..20u8 {
        l.set([b'a', b'b', b'c', b'a' + i], 1);
    }
    assert_eq!(l.as_slice().len(), FeatureList::MAX);
    l.set(*b"abca", 3);
    assert_eq!(l.as_slice()[0], (*b"abca", 3));
}
