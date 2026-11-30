//! Capital forms (`font-variant-caps`), kerning on and off
//! (`font-kerning`), tab stops (`tab-size`) and faces of other widths
//! (`font-stretch`).
//!
//! The fonts the repository ships: Noto Sans has the OpenType features
//! `smcp`, `c2sc` and `kern` (GPOS), but no `pcap`, `c2pc`, `unic` or
//! `titl`, and no `wdth` axis. So petite capitals fall back to its small
//! capitals, `unicase` is made by drawing, and the width is tested with
//! `@font-face` widths (`FaceDesc::stretch`).

mod common;
use common::*;
use rf_text::*;

const EPS: f32 = 1e-3;

fn coll() -> FontCollection {
    let mut fc = FontCollection::new();
    fc.add(regular()); // FontId(0)
    fc
}

fn lay_style(fc: &FontCollection, text: &str, style: TextStyle, options: LayoutOptions) -> TextLayout {
    layout(fc, &[Span { text, style }], &options)
}

fn caps(fc: &FontCollection, text: &str, caps: Caps) -> TextLayout {
    lay_style(fc, text, TextStyle { size: 20.0, caps, ..TextStyle::default() }, LayoutOptions::default())
}

#[test]
fn the_test_font_has_small_caps_and_no_petite_caps() {
    let f = regular();
    assert!(f.has_feature(*b"smcp") && f.has_feature(*b"c2sc") && f.has_feature(*b"tnum"));
    assert!(!f.has_feature(*b"pcap") && !f.has_feature(*b"unic") && !f.has_feature(*b"titl"));
    assert!(!f.has_axis(*b"wdth"));
    assert_eq!(f.width(), 100.0);
}

#[test]
fn small_caps_use_the_fonts_forms() {
    let fc = coll();
    let f = fc.get(FontId(0)).unwrap();
    let plain = caps(&fc, "Ab", Caps::Normal);
    let small = caps(&fc, "Ab", Caps::SmallCaps);
    // the capital stays; the small letter takes another glyph, at the full size
    assert_eq!(small.glyphs[0].glyph, f.glyph_id('A').unwrap());
    assert_ne!(small.glyphs[1].glyph, plain.glyphs[1].glyph);
    assert_ne!(small.glyphs[1].glyph, f.glyph_id('B').unwrap());
    assert!(small.glyphs.iter().all(|g| g.size == 20.0));
    // all-small-caps: the capital too
    let all = caps(&fc, "Ab", Caps::AllSmallCaps);
    assert_ne!(all.glyphs[0].glyph, f.glyph_id('A').unwrap());
    assert_eq!(all.glyphs[1].glyph, small.glyphs[1].glyph);
    // a small capital is narrower than the capital and wider than nothing
    let small_b = caps(&fc, "b", Caps::SmallCaps).width;
    let cap_b = caps(&fc, "B", Caps::Normal).width;
    assert!(small_b > 0.0 && small_b < cap_b, "{small_b} {cap_b}");
    // petite capitals: the font has none, so its small capitals
    assert_eq!(caps(&fc, "Ab", Caps::PetiteCaps).glyphs[..2], small.glyphs[..2]);
    assert_eq!(caps(&fc, "Ab", Caps::AllPetiteCaps).glyphs[..2], all.glyphs[..2]);
    // titling capitals: the font has none, so nothing changes
    assert_eq!(caps(&fc, "Ab", Caps::TitlingCaps).glyphs, plain.glyphs);
    // digits and spaces never change
    assert_eq!(caps(&fc, "1 2", Caps::AllSmallCaps).glyphs, caps(&fc, "1 2", Caps::Normal).glyphs);
}

#[test]
fn caps_the_font_lacks_are_made_from_the_capitals() {
    let fc = coll();
    let f = fc.get(FontId(0)).unwrap();
    // unicase: the font has no `unic`, so the capitals are drawn small
    let l = caps(&fc, "Ab", Caps::Unicase);
    assert_eq!(l.glyphs[0].glyph, f.glyph_id('A').unwrap());
    assert!((l.glyphs[0].size - 20.0 * SMALL_CAPS_SCALE).abs() < EPS);
    let a = f.advance(f.glyph_id('A').unwrap()) / f.metrics().units_per_em as f32;
    assert!((l.glyphs[1].x - a * 20.0 * SMALL_CAPS_SCALE).abs() < EPS);
    // the small letter stays as it is
    assert_eq!(l.glyphs[1].glyph, f.glyph_id('b').unwrap());
    assert_eq!(l.glyphs[1].size, 20.0);
    // carets and clusters are the ones of the text
    assert_eq!(l.glyphs.iter().map(|g| g.cluster).collect::<Vec<_>>(), [0, 1, 2]);
}

#[test]
fn caps_change_the_glyphs_of_one_span_only() {
    let fc = coll();
    let plain = TextStyle { size: 20.0, ..TextStyle::default() };
    let small = TextStyle { caps: Caps::SmallCaps, ..plain };
    let l = layout(&fc, &[Span { text: "ab", style: plain }, Span { text: "ab", style: small }], &LayoutOptions::default());
    assert_eq!(l.glyphs[0].glyph, caps(&fc, "a", Caps::Normal).glyphs[0].glyph);
    assert_eq!(l.glyphs[2].glyph, caps(&fc, "a", Caps::SmallCaps).glyphs[0].glyph);
}

#[test]
fn kerning_can_be_turned_off() {
    let fc = coll();
    let f = fc.get(FontId(0)).unwrap();
    let (a, v) = (f.glyph_id('A').unwrap(), f.glyph_id('V').unwrap());
    assert!(f.kerning(a, v) < 0.0, "the test font kerns A and V");
    let on = lay_style(&fc, "AV", TextStyle { size: 20.0, ..TextStyle::default() }, LayoutOptions::default());
    let off = lay_style(&fc, "AV", TextStyle { size: 20.0, kerning: false, ..TextStyle::default() }, LayoutOptions::default());
    let advance = f.advance(a) * 20.0 / f.metrics().units_per_em as f32;
    assert!((off.glyphs[1].x - advance).abs() < EPS);
    assert!((on.glyphs[1].x - (advance + f.kerning(a, v) * 20.0 / f.metrics().units_per_em as f32)).abs() < EPS);
}

#[test]
fn tabs_go_to_the_next_tab_stop() {
    let fc = coll();
    let st = TextStyle { size: 20.0, ..TextStyle::default() };
    let space = 260.0 * 0.02;
    let x_of_b = |text: &str, tab_size: TabSize| {
        let l = lay_style(&fc, text, st, LayoutOptions { tab_size, ..LayoutOptions::default() });
        l.glyphs[text.find('b').unwrap()].x
    };
    // a number of spaces
    assert!((x_of_b("a\tb", TabSize::Spaces(4.0)) - 4.0 * space).abs() < EPS);
    assert!((x_of_b("\tb", TabSize::Spaces(2.0)) - 2.0 * space).abs() < EPS);
    // two tabs: two stops
    assert!((x_of_b("\t\tb", TabSize::Spaces(2.0)) - 4.0 * space).abs() < EPS);
    // pixels
    assert!((x_of_b("a\tb", TabSize::Px(50.0)) - 50.0).abs() < EPS);
    // text past the first stop goes to the next one
    let w = lay_style(&fc, "aaaaaaaaaa", st, LayoutOptions::default()).width;
    let x = x_of_b("aaaaaaaaaa\tb", TabSize::Px(30.0));
    assert!((x - ((w / 30.0).floor() + 1.0) * 30.0).abs() < EPS, "{x} after {w}");
    // a stop nearer than half a space is passed
    assert!((x_of_b("aaa\tb", TabSize::Px(lay_style(&fc, "aaa", st, LayoutOptions::default()).width + 1.0)) - 2.0 * (lay_style(&fc, "aaa", st, LayoutOptions::default()).width + 1.0)).abs() < EPS);
    // 0: no room
    let a = lay_style(&fc, "a", st, LayoutOptions::default()).width;
    assert!((x_of_b("a\tb", TabSize::Spaces(0.0)) - a).abs() < EPS);
    // on a wrapped line, the stops count from the start of that line
    let text = "aaaa aaaa\tb";
    let l = lay_style(&fc, text, st, LayoutOptions { max_width: Some(80.0), tab_size: TabSize::Px(50.0), ..LayoutOptions::default() });
    assert_eq!(l.lines.len(), 2);
    let b = l.glyphs[text.find('b').unwrap()].x;
    assert!((b - 50.0).abs() < EPS, "{b}");
    // shaped once, broken into lines later: the same
    let opts = LayoutOptions { tab_size: TabSize::Spaces(3.0), ..LayoutOptions::default() };
    let spans = [Span { text: "ab\tc\td", style: st }];
    let shaped = shape(&fc, &spans, &[], &opts, &Features::default());
    assert_eq!(shaped.layout(&fc, &opts), layout(&fc, &spans, &opts));
}

#[test]
fn font_stretch_picks_the_face_of_the_nearest_width() {
    let mut fc = FontCollection::new();
    let normal = fc.add_face(regular(), "Test", FaceDesc::default());
    let narrow = fc.add_face(mono(), "Test", FaceDesc { stretch: Some((75.0, 75.0)), ..FaceDesc::default() });
    assert_eq!(fc.stretched(normal, 100.0), normal);
    assert_eq!(fc.stretched(normal, 75.0), narrow);
    // narrower than normal: the narrower faces come first
    assert_eq!(fc.stretched(normal, 87.5), narrow);
    assert_eq!(fc.stretched(normal, 50.0), narrow);
    // wider: the wider faces first; there is none, and normal is nearer than condensed
    assert_eq!(fc.stretched(normal, 125.0), normal);
    assert_eq!(fc.stretched(narrow, 125.0), normal);
    // the weight stays: a bold that the narrow face lacks is drawn
    let bold = fc.styled_weight(normal, 700, false);
    let narrow_bold = fc.stretched(bold, 75.0);
    assert_eq!(narrow_bold.face(), narrow.face());
    assert_eq!(fc.traits(narrow_bold).weight, 700);
    // CSS width matching
    assert_eq!(width_distance(75.0, 75.0, 75.0), 0);
    assert!(width_distance(62.5, 62.5, 75.0) < width_distance(87.5, 87.5, 75.0));
    assert!(width_distance(150.0, 150.0, 125.0) < width_distance(112.5, 112.5, 125.0));
    assert_eq!(width_distance(50.0, 200.0, 133.0), 0);
}

/// `@font-face` `size-adjust` (`FaceDesc::adjust`): a face at 92.3% is
/// laid out and drawn as the font at 92.3% of the size, and its normal
/// line comes from the scaled metrics. A line height as a number stays.
#[test]
fn size_adjust_scales_advances_glyphs_and_metrics() {
    let mut fc = FontCollection::new();
    let plain = fc.add_face(regular(), "Plain", FaceDesc::default());
    let adj = fc.add_face(regular(), "Adj", FaceDesc { adjust: FaceAdjust { size: 0.923, ..FaceAdjust::NONE }, ..FaceDesc::default() });
    let over = fc.add_face(regular(), "Over", FaceDesc { adjust: FaceAdjust { size: 0.5, ascent: Some(0.8), descent: Some(0.2), line_gap: Some(0.0) }, ..FaceDesc::default() });
    let lay = |font, size: f32, line_height| lay_style(&fc, "PLAY ALONG", TextStyle { font, size, line_height, ..TextStyle::default() }, LayoutOptions::default());
    let a = lay(adj, 66.0, 0.0);
    let p = lay(plain, 66.0 * 0.923, 0.0);
    assert!((a.width - p.width).abs() < EPS, "{} {}", a.width, p.width);
    assert!((a.width - lay(plain, 66.0, 0.0).width * 0.923).abs() < EPS);
    assert_eq!(a.height, p.height);
    assert!(a.glyphs.iter().all(|g| (g.size - 66.0 * 0.923).abs() < EPS));
    // line-height .95: 62.7px, from the font size, not scaled
    assert!((lay(adj, 66.0, 0.95).height - 62.7).abs() < EPS);
    // overrides: parts of the font size, scaled by size-adjust as well
    let m = fc.get(over).unwrap().metrics();
    assert_eq!((m.ascender, m.descender, m.line_gap), (400.0, -100.0, 0.0));
    assert_eq!(lay(over, 100.0, 0.0).height, 50.0);
}
