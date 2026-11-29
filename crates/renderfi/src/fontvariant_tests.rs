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
