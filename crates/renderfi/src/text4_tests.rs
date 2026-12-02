//! The text longhands of CSS Text 4: `white-space-collapse`,
//! `text-wrap-mode` and `text-wrap-style` with their shorthands
//! `white-space` and `text-wrap`, `text-align-last`, `hyphens: auto`,
//! `hyphenate-character`, `line-break` and `text-box`.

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
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    (ui, nodes)
}

fn layout(ui: &Ui, n: NodeId) -> std::sync::Arc<rf_text::TextLayout> {
    ui.layout(n).unwrap().text.clone().unwrap()
}

fn lines(ui: &Ui, n: NodeId) -> usize {
    layout(ui, n).lines.len()
}

fn nowrap(ui: &Ui, n: NodeId) -> bool {
    ui.layout(n).unwrap().style.text.nowrap
}

const LONG: &str = "one two three four five six seven eight nine ten eleven twelve";

#[test]
fn the_longhands_and_the_shorthands_cascade_in_order() {
    let css = "
        text { width: 120px }
        .a { white-space: nowrap; text-wrap-mode: wrap }
        .b { text-wrap-mode: wrap; white-space: nowrap }
        .c { text-wrap: balance; text-wrap-mode: nowrap }
        .d { text-wrap-mode: nowrap; text-wrap: pretty }
        .e { white-space-collapse: break-spaces }
        .f { white-space: break-spaces; white-space-collapse: preserve }
        .g { white-space: pre }
    ";
    let (ui, t) = texts(css, &[(LONG, "class: a"), (LONG, "class: b"), (LONG, "class: c"), (LONG, "class: d"), (LONG, "class: e"), (LONG, "class: f"), (LONG, "class: g")]);
    // a later longhand wins over the shorthand, and the reverse
    assert!(!nowrap(&ui, t[0]) && lines(&ui, t[0]) > 1);
    assert!(nowrap(&ui, t[1]) && lines(&ui, t[1]) == 1);
    assert!(nowrap(&ui, t[2]) && lines(&ui, t[2]) == 1);
    // (text-wrap sets the mode too)
    assert!(!nowrap(&ui, t[3]) && lines(&ui, t[3]) > 1);
    let bits = |n: NodeId| ui.layout(n).unwrap().style.text.bits & rf_core::style::TextStyle::BREAK_SPACES;
    assert_ne!(bits(t[4]), 0);
    assert_eq!(bits(t[5]), 0);
    assert!(nowrap(&ui, t[6]));
    // the style of balance and pretty is kept apart from the mode
    let rare = |n: NodeId| ui.layout(n).unwrap().style.text.rare();
    assert_ne!(rare(t[2]).flags & rf_core::style::TextRare::BALANCE, 0);
    assert_ne!(rare(t[3]).text4 & rf_core::style::TextRare::PRETTY, 0);
}

#[test]
fn a_child_takes_the_longhands_of_its_parent_and_can_change_one() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; width: 120px; white-space: pre; text-wrap-style: balance").unwrap();
    let same = ui.add_text(root, LONG, "").unwrap();
    let wraps = ui.add_text(root, LONG, "text-wrap-mode: wrap").unwrap();
    let plain = ui.add_text(root, LONG, "white-space: normal; text-wrap-style: auto").unwrap();
    let balanced = ui.add_text(root, LONG, "white-space: normal; text-wrap-style: balance").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert!(nowrap(&ui, same) && lines(&ui, same) == 1);
    assert!(!nowrap(&ui, wraps) && lines(&ui, wraps) > 1);
    // balance came from the parent: the lines of the child are balanced
    let widths = |n: NodeId| layout(&ui, n).lines.iter().map(|l| l.width).collect::<Vec<f32>>();
    assert_eq!(widths(wraps), widths(balanced));
    assert_ne!(widths(wraps), widths(plain));
}

/// The words on each line of text node `n` with text `text`.
fn words(ui: &Ui, n: NodeId, text: &str) -> Vec<usize> {
    layout(ui, n).lines.iter().map(|l| text[l.start..l.end].split_whitespace().count()).collect()
}

#[test]
fn pretty_gives_the_last_line_a_second_word() {
    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; align-items: flex-start").unwrap();
    let auto = ui.add_text(root, text, "width: 100px").unwrap();
    let pretty = ui.add_text(root, text, "width: 100px; text-wrap-style: pretty").unwrap();
    ui.set_root(root).unwrap();
    // a width where the usual wrap leaves one word on the last line
    let mut found = false;
    for w in (80..400).step_by(3) {
        ui.set_style(auto, &format!("width: {w}px; overflow-wrap: normal")).unwrap();
        ui.set_style(pretty, &format!("width: {w}px; overflow-wrap: normal; text-wrap-style: pretty")).unwrap();
        ui.update(600.0, 400.0);
        let (a, p) = (words(&ui, auto, text), words(&ui, pretty, text));
        // (pretty changes the lines only to give a short last line, one
        // word or two, more words)
        if a != p {
            found = true;
            assert!(*a.last().unwrap() <= 2, "width {w}: {a:?} {p:?}");
            assert!(p.last().unwrap() > a.last().unwrap(), "width {w}: {a:?} {p:?}");
            assert_eq!(p.len(), a.len());
            assert_eq!(p.iter().sum::<usize>(), 12);
            assert!(layout(&ui, pretty).lines.iter().all(|l| l.width <= w as f32 + 0.5), "width {w}");
        }
        // with more than two words on the last line nothing changes
        if a.last().is_some_and(|n| *n > 2) {
            assert_eq!(a, p, "width {w}");
        }
    }
    assert!(found);
}

#[test]
fn text_align_last() {
    let (ui, t) = texts(
        "text { width: 200px }",
        &[
            (LONG, "text-align: justify"),
            (LONG, "text-align: justify; text-align-last: center"),
            (LONG, "text-align: justify; text-align-last: justify"),
            (LONG, "text-align-last: right"),
            (LONG, "text-align: center"),
            (LONG, "text-align: right; text-align-last: auto"),
        ],
    );
    let last = |n: NodeId| *layout(&ui, n).lines.last().unwrap();
    let first = |n: NodeId| layout(&ui, n).lines[0];
    // justify: the last line starts at the start
    assert_eq!(last(t[0]).x, 0.0);
    assert!((first(t[0]).width - 200.0).abs() < 1.0);
    // center: the last line in the middle, the others justified
    let l = last(t[1]);
    assert!((l.x - (200.0 - l.width) / 2.0).abs() < 1.0, "{l:?}");
    assert!((first(t[1]).width - 200.0).abs() < 1.0);
    // justify: the last line fills the width too
    assert!((last(t[2]).width - 200.0).abs() < 1.0, "{:?}", last(t[2]));
    // right on start-aligned text: only the last line moves
    assert_eq!(first(t[3]).x, 0.0);
    let l = last(t[3]);
    assert!((l.x + l.width - 200.0).abs() < 1.0, "{l:?}");
    // auto: as text-align
    let l = last(t[4]);
    assert!((l.x - (200.0 - l.width) / 2.0).abs() < 1.0);
    let l = last(t[5]);
    assert!((l.x + l.width - 200.0).abs() < 1.0);
    // one line is the last line: text-align-last aligns it
    let (ui, t) = texts("text { width: 300px }", &[("short", "text-align-last: center"), ("short", "text-align: justify; text-align-last: end")]);
    let l = layout(&ui, t[0]).lines[0];
    assert!((l.x - (300.0 - l.width) / 2.0).abs() < 1.0, "{l:?}");
    let l = layout(&ui, t[1]).lines[0];
    assert!((l.x + l.width - 300.0).abs() < 1.0, "{l:?}");
}

#[test]
#[cfg(feature = "hyphenation")]
fn hyphens_auto_breaks_words_where_the_patterns_allow_it() {
    let text = "hyphenation typography international";
    let (ui, t) = texts(
        "text { width: 110px; overflow-wrap: normal }",
        &[(text, "hyphens: auto"), (text, "hyphens: manual"), (text, "hyphens: auto; hyphenate-character: '='"), (text, "hyphens: auto; hyphenate-character: \"\\2010\\2010\"")],
    );
    let breaks = rf_text::hyphenation_breaks(text);
    let auto = layout(&ui, t[0]);
    assert!(auto.lines.len() > 3, "{:?}", auto.lines);
    // some line ends inside a word, at a place of the patterns
    let inside: Vec<usize> = auto.lines.iter().map(|l| l.end).filter(|&e| e < text.len() && text.as_bytes()[e].is_ascii_alphabetic() && text.as_bytes()[e - 1].is_ascii_alphabetic()).collect();
    assert!(!inside.is_empty());
    assert!(inside.iter().all(|e| breaks.contains(e)), "{inside:?} {breaks:?}");
    // manual: only at spaces (the words stick out)
    let manual = layout(&ui, t[1]);
    assert!(manual.lines.iter().all(|l| l.end == text.len() || text.as_bytes()[l.end - 1] == b' ' || text.as_bytes()[l.end] == b' '));
    // the line shows the hyphen as its last glyph, after the letters
    let line = auto.lines.iter().find(|l| inside.contains(&l.end)).unwrap();
    let hy = auto.glyphs[line.glyph_end - 1];
    assert!(hy.x > auto.glyphs[line.glyph_end - 2].x);
    // another hyphenate-character: another glyph
    let eq = layout(&ui, t[2]);
    let line2 = eq.lines.iter().find(|l| inside.contains(&l.end)).unwrap();
    assert_ne!(eq.glyphs[line2.glyph_end - 1].glyph, hy.glyph);
    // two characters: two glyphs at the end of the line
    let two = layout(&ui, t[3]);
    let line3 = two.lines.iter().find(|l| inside.contains(&l.end)).unwrap();
    let (a, b) = (two.glyphs[line3.glyph_end - 2], two.glyphs[line3.glyph_end - 1]);
    assert_eq!(a.glyph, b.glyph);
    assert!(b.x > a.x);
    // the hyphen takes room
    assert!(line3.width > line.width - 0.01);
}

#[test]
#[cfg(feature = "hyphenation")]
fn hyphens_auto_reads_the_language() {
    let text = "hyphenation typography international";
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; flex-direction: column").unwrap();
    let german = ui.add(Some(root), "box", "").unwrap();
    ui.set(german, "lang", "de").unwrap();
    let de = ui.add_text(german, text, "width: 110px; overflow-wrap: normal; hyphens: auto").unwrap();
    let english = ui.add(Some(root), "box", "").unwrap();
    ui.set(english, "lang", "en-US").unwrap();
    let en = ui.add_text(english, text, "width: 110px; overflow-wrap: normal; hyphens: auto").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let ends_in_word = |n: NodeId| layout(&ui, n).lines.iter().any(|l| l.end < text.len() && text.as_bytes()[l.end].is_ascii_alphabetic() && text.as_bytes()[l.end - 1].is_ascii_alphabetic());
    assert!(!ends_in_word(de));
    assert!(ends_in_word(en));
}

#[test]
#[cfg(feature = "hyphenation")]
fn hyphens_auto_makes_the_min_content_width_smaller() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; flex-direction: column; align-items: flex-start").unwrap();
    let plain = ui.add_text(root, "internationalization", "width: min-content").unwrap();
    let hyph = ui.add_text(root, "internationalization", "width: min-content; hyphens: auto").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let w = |n: NodeId| ui.layout(n).unwrap().rect.width;
    assert!(w(hyph) < w(plain) * 0.6, "{} {}", w(hyph), w(plain));
    // and the text breaks into lines that fit that width
    assert!(lines(&ui, hyph) > 1);
    assert!(layout(&ui, hyph).width <= w(hyph) + 0.5);
}

#[test]
fn line_break_rules() {
    // small kana: strict keeps them off the start of a line
    let jp = "あいうっえおかっきくけっこさしっすせっそ";
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; flex-direction: column; align-items: flex-start").unwrap();
    let normal = ui.add_text(root, jp, "").unwrap();
    let strict = ui.add_text(root, jp, "").unwrap();
    ui.set_root(root).unwrap();
    let starts = |ui: &Ui, n: NodeId| layout(ui, n).lines.iter().skip(1).map(|l| jp[l.start..].chars().next().unwrap()).collect::<Vec<_>>();
    let mut normal_kana = false;
    for w in 30..120 {
        ui.set_style(normal, &format!("width: {w}px; overflow-wrap: normal")).unwrap();
        ui.set_style(strict, &format!("width: {w}px; overflow-wrap: normal; line-break: strict")).unwrap();
        ui.update(600.0, 400.0);
        normal_kana |= starts(&ui, normal).contains(&'っ');
        assert!(!starts(&ui, strict).contains(&'っ'), "width {w}");
    }
    assert!(normal_kana);
    // anywhere: a word breaks even where overflow-wrap keeps it whole
    let (ui, t) = texts("text { width: 40px; overflow-wrap: normal }", &[("abcdefghij", ""), ("abcdefghij", "line-break: anywhere")]);
    assert_eq!(lines(&ui, t[0]), 1);
    assert!(lines(&ui, t[1]) > 1);
    assert!(layout(&ui, t[1]).lines.iter().all(|l| l.width <= 40.5));
    // a line may start with a comma, which the usual rules never let
    let commas = "a,b,c,d,e,f,g,h,i,j,k,l";
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; flex-direction: column; align-items: flex-start").unwrap();
    let usual = ui.add_text(root, commas, "").unwrap();
    let anywhere = ui.add_text(root, commas, "").unwrap();
    ui.set_root(root).unwrap();
    let (mut seen_usual, mut seen_anywhere) = (false, false);
    for w in 10..80 {
        ui.set_style(usual, &format!("width: {w}px; overflow-wrap: normal")).unwrap();
        ui.set_style(anywhere, &format!("width: {w}px; overflow-wrap: normal; line-break: anywhere")).unwrap();
        ui.update(600.0, 400.0);
        let comma = |n: NodeId| layout(&ui, n).lines.iter().skip(1).any(|l| commas[l.start..].starts_with(','));
        seen_usual |= comma(usual);
        seen_anywhere |= comma(anywhere);
    }
    assert!(!seen_usual && seen_anywhere);
    // iteration marks: normal keeps them off the start of a line, loose lets them
    let it = "あ々あ々あ々あ々あ々あ々あ々";
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; flex-direction: column; align-items: flex-start").unwrap();
    let normal = ui.add_text(root, it, "").unwrap();
    let loose = ui.add_text(root, it, "line-break: loose").unwrap();
    ui.set_root(root).unwrap();
    let mut loose_mark = false;
    for w in 30..120 {
        ui.set_style(normal, &format!("width: {w}px; overflow-wrap: normal")).unwrap();
        ui.set_style(loose, &format!("width: {w}px; overflow-wrap: normal; line-break: loose")).unwrap();
        ui.update(600.0, 400.0);
        let s = |n: NodeId| layout(&ui, n).lines.iter().skip(1).any(|l| it[l.start..].starts_with('々'));
        assert!(!s(normal), "width {w}");
        loose_mark |= s(loose);
    }
    assert!(loose_mark);
}

#[test]
fn text_box_trims_the_first_and_the_last_line() {
    let (ui, t) = texts(
        "",
        &[
            ("Hxg", ""),
            ("Hxg", "text-box: trim-both cap alphabetic"),
            ("Hxg", "text-box-trim: trim-start; text-box-edge: cap alphabetic"),
            ("Hxg", "text-box-trim: trim-end; text-box-edge: text alphabetic"),
            ("Hxg", "text-box: trim-both ex alphabetic"),
            ("Hxg", "text-box: trim-both text"),
            ("Hxg", "text-box: normal"),
            ("Hxg\nHxg", "text-box: trim-both cap alphabetic"),
        ],
    );
    let h = |n: NodeId| ui.layout(n).unwrap().rect.height;
    let base = |n: NodeId| layout(&ui, n).lines[0].baseline;
    let normal = h(t[0]);
    // cap alphabetic: the box is as high as a capital letter (Noto Sans:
    // 714 of 1000 units, 14.3px at 20px), the baseline at its bottom
    assert!((h(t[1]) - 15.0).abs() <= 1.0, "{}", h(t[1]));
    assert!((base(t[1]) - 14.28).abs() < 0.1, "{}", base(t[1]));
    // only the start: the baseline moves up, the bottom stays
    assert!((base(t[2]) - 14.28).abs() < 0.1);
    assert!(h(t[2]) < normal && h(t[2]) > h(t[1]));
    // only the end: the baseline stays where it was
    assert_eq!(base(t[3]), base(t[0]));
    assert!(h(t[3]) < normal);
    // ex: lower than cap
    assert!(base(t[4]) < base(t[1]) && h(t[4]) < h(t[1]));
    // text: the ascent and descent of the font (Noto Sans: 1069 and 293
    // of 1000 units, more than the line height of 1.25: room is added)
    assert!((base(t[5]) - 21.38).abs() < 0.1, "{}", base(t[5]));
    assert!(h(t[5]) >= normal);
    assert_eq!(h(t[6]), normal);
    // two lines: the space between them stays
    let two = layout(&ui, t[7]);
    assert_eq!(two.lines.len(), 2);
    assert!((two.lines[1].baseline - two.lines[0].baseline - 25.0).abs() < 1.0, "{:?}", two.lines);
    assert!((h(t[7]) - (h(t[1]) + 25.0)).abs() <= 1.0, "{} {}", h(t[7]), h(t[1]));
    // not inherited
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; text-box: trim-both cap alphabetic").unwrap();
    let child = ui.add_text(root, "Hxg", "").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.layout(child).unwrap().rect.height, normal);
}

#[test]
fn bad_values_warn() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block").unwrap();
    ui.add_text(root, "x", "text-box-edge: alphabetic cap").unwrap();
    ui.add_text(root, "x", "hyphenate-character: '12345'").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("text-box-edge")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("hyphenate-character")), "{w:?}");
}

/// `letter-spacing` as in Chromium: it is added after every letter, the
/// last one too, so a shrink-to-fit box around the text grows by the
/// spacing times the number of letters. With `text-transform` the
/// letters measured are the transformed ones, and an `em` of the spacing
/// is the element's font size (also through a custom property).
#[test]
fn letter_spacing_is_after_every_letter_of_the_transformed_text() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    ui.set_stylesheet("t", ":root { --tr: -0.01em } .ask { display: flex; flex-direction: column; align-items: center } h1 { margin: 0; font-size: 28px; font-weight: 800 } .tight { letter-spacing: var(--tr) } .up { text-transform: uppercase }").unwrap();
    let root = ui
        .load_markup(r#"<div style="width: 600px"><div class="ask"><h1 id="plain">WHEN'S YOUR BIRTHDAY?</h1></div><div class="ask"><h1 id="tight" class="tight">WHEN'S YOUR BIRTHDAY?</h1></div><div class="ask"><h1 id="up" class="tight up">When's your birthday?</h1></div><div class="ask"><h1 id="one" class="tight">W</h1></div><div class="ask"><h1 id="one-plain">W</h1></div></div>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let w = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect.width;
    // 21 letters, each 0.28px less (widths are in 1/64 px, as in Chromium)
    let spaced = w("plain") - 21.0 * 0.28;
    assert!((w("tight") - spaced).abs() <= 1.0 / 64.0, "{} {}", w("tight"), spaced);
    assert_eq!(w("up"), w("tight"), "the uppercase letters are measured");
    assert!((w("one-plain") - 0.28 - w("one")).abs() <= 1.0 / 64.0, "one letter has its spacing too");
}
