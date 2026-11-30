//! Text and font extras: `text-underline-offset`,
//! `text-underline-position`, `text-decoration-thickness` (percentages,
//! `from-font`, transitions), `tab-size`, `font-variant-caps` (and the
//! `font-variant` and `font` shorthands), `font-kerning` and
//! `font-stretch`.

use crate::Ui;
use rf_core::NodeId;

/// Text nodes with the inline styles `texts` under a 20px root, laid out.
fn texts(css: &str, texts: &[(&str, &str)]) -> (Ui, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
    let nodes = texts.iter().map(|(text, style)| ui.add_text(root, text, style).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(600.0, 400.0);
    (ui, nodes)
}

fn layout(ui: &Ui, n: NodeId) -> std::sync::Arc<rf_text::TextLayout> {
    ui.layout(n).unwrap().text.clone().unwrap()
}

/// The first decoration line of `n`.
fn deco(ui: &Ui, n: NodeId) -> crate::frame::Decoration {
    ui.layout(n).unwrap().decorations.as_ref().expect("a decoration")[0].clone()
}

fn baseline(ui: &Ui, n: NodeId) -> f32 {
    layout(ui, n).lines[0].baseline
}

#[test]
fn underline_offset_and_thickness() {
    let (mut ui, t) = texts(
        ".u { text-decoration: underline }",
        &[
            ("auto", "class: u"),
            ("offset", "class: u; text-underline-offset: 6px"),
            ("percent", "class: u; text-underline-offset: 25%; text-decoration-thickness: 20%"),
            ("from font", "class: u; text-underline-offset: from-font; text-decoration-thickness: from-font"),
            ("thick", "class: u; text-decoration-thickness: 3px"),
            ("under", "class: u; text-underline-position: under"),
            ("up", "class: u; text-underline-offset: -0.5em"),
        ],
    );
    let auto = deco(&ui, t[0]);
    // 6px below the baseline
    assert_eq!(deco(&ui, t[1]).rect.y, (baseline(&ui, t[1]) + 6.0).round());
    // a percentage is of 1em: 25% of 20px is 5px, 20% is 4px
    let p = deco(&ui, t[2]);
    assert_eq!(p.rect.y, (baseline(&ui, t[2]) + 5.0).round());
    assert_eq!(p.rect.height, 4.0);
    // from-font is what the font says, as auto
    assert_eq!(deco(&ui, t[3]).rect.y, auto.rect.y);
    assert_eq!(deco(&ui, t[3]).rect.height, auto.rect.height);
    assert_eq!(deco(&ui, t[4]).rect.height, 3.0);
    // under: below the descenders, lower than the font's place
    let under = deco(&ui, t[5]);
    assert!(under.rect.y > auto.rect.y + 2.0, "under {} auto {}", under.rect.y, auto.rect.y);
    // a negative offset moves the line up, over the baseline
    assert!(deco(&ui, t[6]).rect.y < baseline(&ui, t[6]));
    // the lines are drawn as rectangles of these sizes on every renderer
    let dl = ui.display_list();
    assert!(dl.cmds.iter().any(|c| matches!(c, rf_render::Cmd::Rect { rect, .. } if rect.height == 4.0)));
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn a_percentage_thickness_follows_the_font_size_of_each_child() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; text-decoration: underline; text-decoration-thickness: 10%; text-underline-offset: 10%").unwrap();
    let small = ui.add_text(root, "small", "").unwrap();
    let big = ui.add_text(root, "big", "font-size: 40px").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(deco(&ui, small).rect.height, 2.0);
    assert_eq!(deco(&ui, big).rect.height, 4.0);
    assert_eq!(deco(&ui, big).rect.y, (baseline(&ui, big) + 4.0).round());
}

#[test]
fn underline_offset_and_thickness_transition() {
    let (mut ui, t) = texts(
        ".u { text-decoration: underline; text-underline-offset: 0px; text-decoration-thickness: 2px; transition: text-underline-offset 1s linear, text-decoration-thickness 1s linear } .u.on { text-underline-offset: 10px; text-decoration-thickness: 6px }",
        &[("moves", "class: u")],
    );
    let base = baseline(&ui, t[0]);
    assert_eq!(deco(&ui, t[0]).rect.y, base.round());
    ui.set(t[0], "class", "u on").unwrap();
    ui.set_time(0.0);
    ui.update(600.0, 400.0);
    ui.set_time(0.5);
    ui.update(600.0, 400.0);
    let mid = deco(&ui, t[0]);
    assert_eq!(mid.rect.y, (base + 5.0).round());
    assert!((mid.rect.height - 4.0).abs() < 0.01, "{}", mid.rect.height);
    ui.set_time(1.5);
    ui.update(600.0, 400.0);
    assert_eq!(deco(&ui, t[0]).rect.y, (base + 10.0).round());
    assert_eq!(deco(&ui, t[0]).rect.height, 6.0);
}

#[test]
fn tabs_go_to_the_tab_stops_of_tab_size() {
    let (mut ui, t) = texts(
        ".four { tab-size: 4 } .two { tab-size: 2 }",
        &[
            ("a\tb", "white-space: pre"),
            ("a\tb", "white-space: pre; class: four"),
            ("a\tb", "white-space: pre; tab-size: 30px"),
            ("a\tb", "white-space: pre; tab-size: 0"),
            ("a b", "white-space: pre"),
            ("aaaaaaaaaaaaaaaaaaaaaaaa\tb", "white-space: pre; tab-size: 30px"),
        ],
    );
    let x_of_b = |ui: &Ui, n: NodeId| {
        let l = layout(ui, n);
        l.glyphs[2].x.max(l.glyphs.iter().find(|g| g.cluster == l.text_len - 1).unwrap().x)
    };
    let space = x_of_b(&ui, t[4]) - layout(&ui, t[4]).glyphs[1].x;
    assert!(space > 0.0);
    // 8 spaces by default, as on the web; counted from the line's start
    assert!((x_of_b(&ui, t[0]) - 8.0 * space).abs() < 0.01, "{} {space}", x_of_b(&ui, t[0]));
    assert!((x_of_b(&ui, t[1]) - 4.0 * space).abs() < 0.01);
    assert!((x_of_b(&ui, t[2]) - 30.0).abs() < 0.01);
    assert!((x_of_b(&ui, t[3]) - layout(&ui, t[3]).glyphs[1].x).abs() < 0.01, "0: the tab takes no room");
    // past the first stop: the next one
    let b = x_of_b(&ui, t[5]);
    assert!(b > 30.0 && (b / 30.0 - (b / 30.0).round()).abs() < 1e-3, "{b}");
    // a change of tab-size lays the text out again
    ui.set(t[1], "class", "two").unwrap();
    ui.update(600.0, 400.0);
    // (the "a" is wider than 2 spaces: the second stop)
    assert!((x_of_b(&ui, t[1]) - 4.0 * space).abs() < 0.01, "{}", x_of_b(&ui, t[1]) / space);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn small_caps_and_the_font_variant_shorthands() {
    let (ui, t) = texts(
        ".sc { font-variant-caps: small-caps } .short { font-variant: small-caps tabular-nums } .font { font: small-caps 20px sans } .feat { font-feature-settings: \"smcp\" } .all { font-variant-caps: all-small-caps } .uni { font-variant-caps: unicase }",
        &[("Small caps", ""), ("Small caps", "class: sc"), ("Small caps", "class: short"), ("Small caps", "class: font"), ("Small caps", "class: feat"), ("Small caps", "class: all"), ("Small caps", "class: uni")],
    );
    let ids = |n: NodeId| layout(&ui, n).glyphs.iter().map(|g| g.glyph.0).collect::<Vec<_>>();
    let (plain, sc) = (ids(t[0]), ids(t[1]));
    // the capital stays, the small letters take the font's small capitals
    assert_eq!(plain[0], sc[0]);
    assert_ne!(plain[1], sc[1]);
    // the shorthands and the feature give the same
    assert_eq!(ids(t[2]), sc);
    assert_eq!(ids(t[3]), sc);
    assert_eq!(ids(t[4]), sc);
    // all small caps: the capital too
    assert_ne!(ids(t[5])[0], plain[0]);
    // unicase: the font has no unic, so the capital is drawn small
    let uni = layout(&ui, t[6]);
    assert_eq!(uni.glyphs[0].glyph.0, plain[0]);
    assert!((uni.glyphs[0].size - 20.0 * rf_text::SMALL_CAPS_SCALE).abs() < 0.01);
    // small caps are narrower than capitals
    let (sc_w, plain_w) = (layout(&ui, t[1]).width, layout(&ui, t[0]).width);
    assert!(sc_w != plain_w, "{sc_w} {plain_w}");
}

#[test]
fn kerning_turns_off() {
    let (ui, t) = texts(".none { font-kerning: none } .feat { font-feature-settings: \"kern\" 0 }", &[("AV", ""), ("AV", "font-kerning: normal"), ("AV", "class: none"), ("AV", "class: feat")]);
    let x = |n: NodeId| layout(&ui, n).glyphs[1].x;
    assert_eq!(x(t[0]), x(t[1]));
    assert!(x(t[2]) > x(t[0]), "A and V move apart without kerning: {} {}", x(t[2]), x(t[0]));
    assert_eq!(x(t[2]), x(t[3]));
}

#[test]
fn font_stretch_picks_a_narrower_face() {
    let mut ui = Ui::with_threads(1);
    let font = |name: &str| rf_text::Font::from_bytes(std::fs::read(format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
    let normal = ui.fonts_mut().add_face(font("NotoSans-Regular.ttf"), "Test Family", rf_text::FaceDesc::default());
    let narrow = ui.fonts_mut().add_face(font("NotoSansMono-Regular.ttf"), "Test Family", rf_text::FaceDesc { stretch: Some((75.0, 75.0)), ..rf_text::FaceDesc::default() });
    ui.set_stylesheet("main", ".f { font-family: 'Test Family' } .c { font-stretch: condensed } .w { font-width: 80% } .x { font-stretch: expanded }").unwrap();
    let root = ui.add(None, "box", "display: block; font-size: 20px").unwrap();
    let t: Vec<NodeId> = ["f", "f c", "f w", "f x"].iter().map(|c| ui.add_text(root, "ab", &format!("class: {c}")).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let face = |ui: &Ui, n: NodeId| layout(ui, n).glyphs[0].font.face();
    assert_eq!(face(&ui, t[0]), normal.face());
    assert_eq!(face(&ui, t[1]), narrow.face());
    assert_eq!(face(&ui, t[2]), narrow.face(), "80%: the narrower faces come first");
    assert_eq!(face(&ui, t[3]), normal.face(), "expanded: no wider face, and normal is nearer");
    // inherited, and a change lays the text out again
    ui.set(root, "font-stretch", "condensed").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(face(&ui, t[0]), narrow.face());
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn font_stretch_transitions_and_bad_values_warn() {
    let (mut ui, t) = texts(".s { transition: font-stretch 1s linear } .s.on { font-stretch: 50% }", &[("x", "class: s"), ("x", "font-stretch: wide"), ("x", "tab-size: -1")]);
    ui.set(t[0], "class", "s on").unwrap();
    ui.set_time(0.0);
    ui.update(600.0, 400.0);
    ui.set_time(0.5);
    ui.update(600.0, 400.0);
    assert!((ui.layout(t[0]).unwrap().style.text.rare().stretch() - 75.0).abs() < 0.01);
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("font-stretch") && w.contains("tab-size"), "{w}");
}

/// The glyph ids of the text of `n` (without the paragraph end).
fn glyph_ids(ui: &Ui, n: NodeId) -> Vec<u16> {
    let l = layout(ui, n);
    l.glyphs.iter().filter(|g| g.cluster < l.text_len).map(|g| g.glyph.0).collect()
}

#[test]
fn font_variant_longhands_and_feature_settings_reach_the_shaper() {
    let (ui, t) = texts(
        "",
        &[
            ("0123 1/2 1ao x2", ""),
            ("0123 1/2 1ao x2", "font-variant-numeric: oldstyle-nums"),
            ("0123 1/2 1ao x2", "font-variant-numeric: slashed-zero diagonal-fractions"),
            ("0123 1/2 1ao x2", "font-variant-numeric: ordinal"),
            ("0123 1/2 1ao x2", "font-variant-position: super"),
            ("0123 1/2 1ao x2", "font-feature-settings: \"onum\""),
            ("0123 1/2 1ao x2", "font-variant: oldstyle-nums ordinal"),
            ("0123 1/2 1ao x2", "font-variant-numeric: oldstyle-nums; font-feature-settings: \"onum\" 0"),
            ("0123 1/2 1ao x2", "font-variant: sub"),
        ],
    );
    let g: Vec<Vec<u16>> = t.iter().map(|&n| glyph_ids(&ui, n)).collect();
    let plain = &g[0];
    // (the places of the text: 0123 at 0..4, 1/2 at 5..8, 1ao at 9..12, x2 at 13..15)
    assert_ne!(g[1][..4], plain[..4], "old style digits");
    assert_ne!(g[2][0], plain[0], "slashed zero");
    assert!(g[2][5..8].iter().zip(&plain[5..8]).all(|(a, b)| a != b), "a fraction");
    assert_ne!(g[3][10..12], plain[10..12], "ordinals");
    assert_eq!(g[3][..4], plain[..4], "the digits stay");
    assert_ne!(g[4][14], plain[14], "a superscript");
    assert_eq!(g[5], g[1], "font-feature-settings: onum is old style digits");
    assert_eq!(g[6][..4], g[1][..4], "the shorthand sets the numeric part");
    assert_eq!(g[6][10..12], g[3][10..12], "with its ordinals");
    assert!(g[8][14] != plain[14] && g[8][14] != g[4][14], "and the position: sub, not super");
    assert_eq!(&g[7], plain, "font-feature-settings comes after font-variant-numeric");
    // the shorthand and the longhands
    let (ui, t) = texts("", &[("x", "font-variant: jis83 full-width historical-forms discretionary-ligatures"), ("x", "font-variant: normal")]);
    let r = ui.layout(t[0]).unwrap().style.text.rare();
    let tags: Vec<[u8; 4]> = r.variant_features().collect();
    assert!(tags.contains(b"jp83") && tags.contains(b"fwid") && tags.contains(b"hist") && tags.contains(b"dlig"), "{tags:?}");
    assert_eq!(ui.layout(t[1]).unwrap().style.text.rare().variants, 0);
}

#[test]
fn font_synthesis_turns_off_made_up_faces() {
    let (ui, t) = texts(
        "",
        &[
            ("Ab", "font-style: italic"),
            ("Ab", "font-style: italic; font-synthesis: none"),
            ("Ab", "font-style: italic; font-synthesis: weight"),
            ("Ab", "font-family: mono; font-weight: bold"),
            ("Ab", "font-family: mono; font-weight: bold; font-synthesis-weight: none"),
            ("Ab", "font-family: mono; font-variant-caps: unicase"),
            ("Ab", "font-family: mono; font-variant-caps: unicase; font-synthesis-small-caps: none"),
        ],
    );
    let font = |n: NodeId| layout(&ui, n).glyphs[0].font;
    let oblique = |n: NodeId| font(n).0 & rf_text::FontId::OBLIQUE != 0;
    let bold = |n: NodeId| font(n).0 & (rf_text::FontId::BOLD | rf_text::FontId::WEIGHT) != 0;
    // the built-in sans has no italic face: it is slanted, unless synthesis is off
    assert!(oblique(t[0]));
    assert!(!oblique(t[1]));
    assert!(!oblique(t[2]), "style is not in the list");
    // the built-in mono has no bold face
    assert!(bold(t[3]));
    assert!(!bold(t[4]));
    // unicase makes the capital small (Noto has no unic), unless synthesis is off
    let size = |n: NodeId| layout(&ui, n).glyphs[0].size;
    assert!(size(t[5]) < 20.0);
    assert_eq!(size(t[6]), 20.0);
}

/// Noto Sans with an `fvar` table of one optical size axis (8 to 72,
/// default 14) and nothing that varies: an instance of it has its own id.
fn opsz_font() -> rf_text::Font {
    let data = std::fs::read(format!("{}/../../assets/fonts/NotoSans-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let be16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_be_bytes());
    let be32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_be_bytes());
    let u32_at = |o: usize| u32::from_be_bytes(data[o..o + 4].try_into().unwrap());
    let n = u16::from_be_bytes([data[4], data[5]]) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..n)
        .map(|i| {
            let r = 12 + 16 * i;
            let (off, len) = (u32_at(r + 8) as usize, u32_at(r + 12) as usize);
            (data[r..r + 4].try_into().unwrap(), data[off..off + len].to_vec())
        })
        .collect();
    let mut fvar = Vec::new();
    for v in [1u16, 0, 16, 2, 1, 20, 0, 0] {
        be16(&mut fvar, v);
    }
    fvar.extend_from_slice(b"opsz");
    for v in [8.0f32, 14.0, 72.0] {
        be32(&mut fvar, (v * 65536.0) as u32);
    }
    be16(&mut fvar, 0);
    be16(&mut fvar, 256);
    tables.push((*b"fvar", fvar));
    tables.sort_by_key(|t| t.0);
    let mut out = Vec::new();
    be32(&mut out, 0x0001_0000);
    be16(&mut out, tables.len() as u16);
    out.extend_from_slice(&[0; 6]);
    let mut off = 12 + 16 * tables.len();
    for (tag, t) in &tables {
        out.extend_from_slice(tag);
        be32(&mut out, 0);
        be32(&mut out, off as u32);
        be32(&mut out, t.len() as u32);
        off += t.len().div_ceil(4) * 4;
    }
    for (_, t) in &tables {
        out.extend_from_slice(t);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    rf_text::Font::from_bytes(out).unwrap()
}

#[test]
fn font_optical_sizing_sets_the_opsz_axis_or_leaves_it() {
    let mut ui = Ui::with_threads(1);
    let base = ui.fonts_mut().add_face(opsz_font(), "Opsz", rf_text::FaceDesc::default());
    assert!(ui.fonts().get(base).unwrap().has_axis(*b"opsz"));
    ui.set_stylesheet("main", "text { font-family: 'Opsz' }").unwrap();
    let root = ui.add(None, "box", "display: block; font-size: 20px").unwrap();
    let auto = ui.add_text(root, "ab", "").unwrap();
    let none = ui.add_text(root, "ab", "font-optical-sizing: none").unwrap();
    let set = ui.add_text(root, "ab", "font-optical-sizing: none; font-variation-settings: \"opsz\" 30").unwrap();
    let at14 = ui.add_text(root, "ab", "font-size: 14px").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let face = |n: NodeId| layout(&ui, n).glyphs[0].font.face();
    let instance = |n: NodeId| face(n).0 & rf_text::FontId::INSTANCE != 0;
    assert!(instance(auto), "auto: the font size is the optical size");
    assert_eq!(face(none), base.face(), "none: the default of the axis");
    assert!(instance(set) && face(set) != face(auto));
    assert_eq!(face(at14), base.face(), "14 is the axis' default");
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}
