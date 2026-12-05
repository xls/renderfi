//! `@media`: comma lists, `not`, `or`, nesting, ranges, and the features
//! of the user and the device.

mod common;

use rf_markup::{ColorScheme, Contrast, Media, MediaEnv, Pointer, PointerDevices, StyleIndex, parse_media_query, parse_stylesheet};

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
    let dark = MediaEnv { color_scheme: ColorScheme::Dark, contrast: Contrast::More, pointer: PointerDevices::TOUCH, ..MediaEnv::default() };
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
fn less_transparency_and_the_focus_of_the_window() {
    let plain = MediaEnv::default();
    let less = MediaEnv { reduced_transparency: true, window_inactive: true, ..MediaEnv::default() };
    let v = (500.0, 500.0);
    assert!(!holds("(prefers-reduced-transparency: reduce)", &plain, v) && holds("(prefers-reduced-transparency: reduce)", &less, v));
    assert!(holds("(prefers-reduced-transparency)", &less, v) && !holds("(prefers-reduced-transparency)", &plain, v));
    assert!(holds("(prefers-reduced-transparency: no-preference)", &plain, v) && !holds("(prefers-reduced-transparency: no-preference)", &less, v));
    // renderfi's: the window has the focus or not
    assert!(holds("(window-focus: active)", &plain, v) && !holds("(window-focus: inactive)", &plain, v));
    assert!(holds("(window-focus: inactive)", &less, v) && !holds("(window-focus: active)", &less, v));
    assert!(holds("(window-focus)", &plain, v));
    assert!(parse_media_query("(window-focus: sleepy)").unwrap_err().message.contains("active or inactive"));
    assert_eq!(parse_media_query("(prefers-reduced-transparency: reduce) and (window-focus: inactive)").unwrap().to_string(), "(prefers-reduced-transparency: reduce) and (window-focus: inactive)");
}

#[test]
fn any_pointer_and_any_hover_ask_about_every_device() {
    let v = (500.0, 500.0);
    let at = |pointer| MediaEnv { pointer, ..MediaEnv::default() };
    // a desktop with a mouse
    let mouse = at(PointerDevices::MOUSE);
    assert!(holds("(pointer: fine) and (hover: hover) and (any-pointer: fine) and (any-hover: hover)", &mouse, v));
    assert!(!holds("(any-pointer: coarse)", &mouse, v) && !holds("(pointer: coarse)", &mouse, v));
    // a phone: a finger only
    let phone = at(PointerDevices::TOUCH);
    assert!(holds("(pointer: coarse) and (hover: none) and (any-pointer: coarse) and (any-hover: none)", &phone, v));
    assert!(!holds("(any-pointer: fine)", &phone, v) && !holds("(any-hover)", &phone, v) && holds("(any-pointer)", &phone, v));
    // a laptop with a touch screen: the main pointer is the touchpad, a finger is there too
    let laptop = at(PointerDevices { any_coarse: true, ..PointerDevices::MOUSE });
    assert!(holds("(pointer: fine) and (any-pointer: coarse) and (any-pointer: fine) and (hover: hover)", &laptop, v));
    assert!(!holds("(pointer: coarse)", &laptop, v));
    // no pointer at all (a TV)
    let none = at(PointerDevices { pointer: Pointer::None, hover: false, any_fine: false, any_coarse: false, any_hover: false });
    assert!(holds("(any-pointer: none) and (pointer: none)", &none, v) && !holds("(any-pointer)", &none, v));
    assert!(parse_media_query("(any-pointer: big)").unwrap_err().message.contains("fine, coarse or none"));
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

#[test]
fn resolution() {
    let at = |scale: f32| MediaEnv { resolution: scale, ..MediaEnv::default() };
    let vp = (800.0, 600.0);
    for (src, yes, no) in [
        ("(min-resolution: 2dppx)", 2.0, 1.5),
        ("(min-resolution: 2x)", 2.0, 1.0),
        ("(min-resolution: 192dpi)", 2.0, 1.0),
        ("(min-resolution: 75dpcm)", 2.0, 1.0),
        ("(max-resolution: 1dppx)", 1.0, 1.25),
        ("(resolution: 1dppx)", 1.0, 2.0),
        ("(resolution >= 2dppx)", 3.0, 1.0),
        ("(1dppx < resolution <= 2dppx)", 2.0, 1.0),
        ("(-webkit-min-device-pixel-ratio: 2)", 2.0, 1.0),
        ("(-webkit-max-device-pixel-ratio: 1.5)", 1.5, 2.0),
        ("(-webkit-device-pixel-ratio: 2)", 2.0, 3.0),
        ("not (min-resolution: 2dppx)", 1.0, 2.0),
        ("(min-width: 600px) and (min-resolution: 2dppx)", 2.0, 1.0),
    ] {
        assert!(holds(src, &at(yes), vp), "{src} at {yes}");
        assert!(!holds(src, &at(no), vp), "{src} at {no}");
    }
    assert!(holds("(resolution)", &at(1.0), vp));
    for bad in ["(min-resolution: 2px)", "(min-resolution: 2)", "(-webkit-min-device-pixel-ratio: 2x)"] {
        assert!(parse_media_query(bad).is_err(), "{bad}");
    }
    // the index decides it once; a new scale needs a new index
    let m = parse_media_query("(min-resolution: 2dppx)").unwrap();
    assert!(m.reads_resolution() && m.reads_env());
    assert!(!parse_media_query("(min-width: 1px)").unwrap().reads_resolution());
    assert_eq!(m.to_string(), "(min-resolution: 2dppx)");
    // a resolution is no size of a container
    assert!(rf_markup::parse_stylesheet("@container (min-resolution: 2dppx) { .a { color: red } }").is_err());
}

/// `(dynamic-range)` and `(video-dynamic-range)`: `standard` always holds,
/// `high` only when the platform says the screen and the app show HDR.
#[test]
fn dynamic_range() {
    let sheet = rf_markup::parse_stylesheet("@media (dynamic-range: standard) { .s { x: 1 } } @media (dynamic-range: high) { .h { x: 1 } } @media (video-dynamic-range: high) { .v { x: 1 } } @media (dynamic-range) { .b { x: 1 } }").unwrap();
    let holds = |hdr: bool| {
        let env = rf_markup::MediaEnv { high_dynamic_range: hdr, ..Default::default() };
        sheet.rules.iter().map(|r| r.media.as_ref().is_none_or(|m| m.matches_env(&env, (100.0, 100.0)))).collect::<Vec<_>>()
    };
    assert_eq!(holds(false), [true, false, false, true]);
    assert_eq!(holds(true), [true, true, true, true]);
    assert!(rf_markup::parse_stylesheet("@media (dynamic-range: wide) { .a { x: 1 } }").is_err());
}
