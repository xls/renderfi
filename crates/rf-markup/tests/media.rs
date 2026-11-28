//! `@media`: comma lists, `not`, `or`, nesting, ranges, and the features
//! of the user and the device.

mod common;

use rf_markup::{ColorScheme, Contrast, Media, MediaEnv, Pointer, StyleIndex, parse_media_query, parse_stylesheet};

fn holds(src: &str, env: &MediaEnv, viewport: (f32, f32)) -> bool {
    parse_media_query(src).unwrap_or_else(|e| panic!("{src}: {e}")).matches_env(env, viewport)
}

#[test]
fn lists_not_and_or() {
    let env = MediaEnv::default();
    let w = |x: f32| (x, 500.0);
    assert!(holds("(max-width: 100px), (min-width: 900px)", &env, w(950.0)));
    assert!(!holds("(max-width: 100px), (min-width: 900px)", &env, w(500.0)));
    assert!(holds("not (max-width: 100px)", &env, w(500.0)));
    assert!(holds("not all and (max-width: 100px)", &env, w(500.0)), "not negates the whole query");
    assert!(!holds("not screen and (min-width: 100px)", &env, w(500.0)));
    assert!(holds("(max-width: 100px) or (min-width: 400px)", &env, w(500.0)));
    assert!(holds("((max-width: 100px) or (min-width: 400px)) and (min-height: 10px)", &env, w(500.0)));
    assert!(holds("only screen and (min-width: 10px)", &env, w(500.0)));
    assert!(!holds("print", &env, w(500.0)));
    assert!(holds("not print", &env, w(500.0)));
    assert!(holds("print, (min-width: 1px)", &env, w(500.0)));
}

#[test]
fn ranges() {
    let env = MediaEnv::default();
    for (src, yes, no) in [
        ("(width >= 600px)", 600.0, 599.0),
        ("(width > 600px)", 601.0, 600.0),
        ("(600px < width)", 601.0, 600.0),
        ("(400px <= width < 800px)", 400.0, 800.0),
        ("(800px > width >= 400px)", 799.0, 399.0),
        ("(width: 500px)", 500.0, 501.0),
        ("(min-width: 30em)", 480.0, 479.0),
    ] {
        assert!(holds(src, &env, (yes, 10.0)), "{src} at {yes}");
        assert!(!holds(src, &env, (no, 10.0)), "{src} at {no}");
    }
    assert!(holds("(height <= 10px)", &env, (500.0, 10.0)));
    assert!(holds("(aspect-ratio >= 16/9)", &env, (1920.0, 1080.0)));
    assert!(!holds("(min-aspect-ratio: 2/1)", &env, (1920.0, 1080.0)));
    assert!(parse_media_query("(1px < height < 2px < 3px)").is_err());
}

#[test]
fn orientation() {
    let env = MediaEnv::default();
    assert!(holds("(orientation: landscape)", &env, (800.0, 600.0)));
    assert!(holds("(orientation: portrait)", &env, (600.0, 800.0)));
    assert!(holds("(orientation: portrait)", &env, (600.0, 600.0)), "a square is portrait");
}

#[test]
fn user_and_device_features() {
    let light = MediaEnv::default();
    let dark = MediaEnv { color_scheme: ColorScheme::Dark, contrast: Contrast::More, pointer: Pointer::Coarse, hover: false, ..MediaEnv::default() };
    let v = (500.0, 500.0);
    assert!(holds("(prefers-color-scheme: light)", &light, v) && !holds("(prefers-color-scheme: dark)", &light, v));
    assert!(holds("(prefers-color-scheme: dark)", &dark, v));
    assert!(holds("(prefers-contrast: more)", &dark, v) && holds("(prefers-contrast)", &dark, v) && !holds("(prefers-contrast)", &light, v));
    assert!(holds("(hover: hover) and (pointer: fine)", &light, v));
    assert!(holds("(hover: none) and (pointer: coarse)", &dark, v));
    assert!(holds("(any-hover: none)", &dark, v) && holds("(pointer)", &dark, v));
    assert!(holds("(forced-colors: none) and (prefers-reduced-transparency: no-preference)", &light, v));
    assert!(!holds("(forced-colors: active)", &light, v));
    assert!(parse_media_query("(prefers-color-scheme: blue)").unwrap_err().message.contains("light or dark"));
}

#[test]
fn the_index_decides_the_environment_once() {
    let m = parse_media_query("(prefers-color-scheme: dark) and (min-width: 600px), print").unwrap();
    let dark = MediaEnv { color_scheme: ColorScheme::Dark, ..MediaEnv::default() };
    assert_eq!(m.with_env(&MediaEnv::default()), Err(false));
    match m.with_env(&dark) {
        Ok(Media::Query(q)) => assert_eq!(q.min_width, Some(600.0)),
        r => panic!("{r:?}"),
    }
    assert_eq!(parse_media_query("not (prefers-color-scheme: dark)").unwrap().with_env(&dark), Err(false));
    assert!(m.reads_env());
    assert!(!parse_media_query("(min-width: 1px), (orientation: portrait)").unwrap().reads_env());
}

#[test]
fn rules_follow_the_color_scheme() {
    let css = "box { a: light } @media (prefers-color-scheme: dark) { box { a: dark } } @media not all and (prefers-color-scheme: dark), (max-width: 100px) { box { b: x } }";
    let sheets = [parse_stylesheet(css).unwrap()];
    let mut tree = common::Tree::new();
    let node = tree.add(None, "box", None, "");
    let values = |scheme: ColorScheme, width: f32| {
        let env = MediaEnv { color_scheme: scheme, ..MediaEnv::default() };
        let c = StyleIndex::for_env(&sheets, env).cascade(tree.el(node), (width, 100.0), &[], &Default::default());
        c.declarations.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(values(ColorScheme::Light, 800.0), "a=light b=x");
    assert_eq!(values(ColorScheme::Dark, 800.0), "a=dark");
    assert_eq!(values(ColorScheme::Dark, 50.0), "a=dark b=x");
}

#[test]
fn printing() {
    let m = parse_media_query("screen and (min-width: 600px), not (prefers-color-scheme: dark)").unwrap();
    assert_eq!(m.to_string(), "(min-width: 600px) or (not (prefers-color-scheme: dark))");
    // and reads back the same
    let again = parse_media_query(&m.to_string()).unwrap();
    assert_eq!(again, m);
}
