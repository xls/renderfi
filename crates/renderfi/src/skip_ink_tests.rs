//! `text-decoration-skip-ink` (skip_ink.rs): underlines and overlines
//! have gaps where glyphs cross them; `none` keeps them whole; the
//! offset, the thickness and the position of the underline still work.

use crate::Ui;
use crate::frame::Decoration;
use rf_core::NodeId;

/// Text nodes with the inline styles `texts` under a 20px root, laid out.
fn texts(texts: &[(&str, &str)]) -> (Ui, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
    let nodes = texts.iter().map(|(text, style)| ui.add_text(root, text, style).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    (ui, nodes)
}

fn lines(ui: &Ui, n: NodeId) -> Vec<Decoration> {
    ui.layout(n).unwrap().decorations.clone().map_or(Vec::new(), Vec::from)
}

/// The x ranges (from one glyph to the next) of the glyphs of `n` with a
/// descender.
fn descenders(ui: &Ui, n: NodeId, text: &str) -> Vec<(f32, f32)> {
    let tl = ui.layout(n).unwrap().text.clone().unwrap();
    let g = &tl.glyphs;
    (0..g.len()).filter(|&i| text[g[i].cluster..].starts_with(['g', 'j', 'p', 'q', 'y'])).map(|i| (g[i].x, g.get(i + 1).map_or(g[i].x + g[i].size * 0.5, |n| n.x))).collect()
}

#[test]
fn underlines_leave_gaps_at_descenders() {
    let text = "a gjpqy line";
    let (ui, t) = texts(&[(text, "text-decoration: underline"), (text, "text-decoration: underline; text-decoration-skip-ink: none"), (text, "text-decoration: underline; text-decoration-skip-ink: all"), ("mmm nnn", "text-decoration: underline")]);
    let auto = lines(&ui, t[0]);
    let none = lines(&ui, t[1]);
    assert_eq!(none.len(), 1, "none: one whole line");
    assert!(auto.len() >= 3, "auto: cut at the descenders: {auto:?}");
    // the pieces lie inside the whole line, in order, and leave the descenders free
    let whole = none[0].rect;
    let mut at = whole.x - 0.01;
    for d in &auto {
        assert!(d.rect.x >= at && d.rect.x + d.rect.width <= whole.x + whole.width + 0.01, "{auto:?}");
        assert_eq!((d.rect.y, d.rect.height), (whole.y, whole.height));
        at = d.rect.x + d.rect.width;
    }
    // under each descender the line has a gap of a pixel or more
    for (a, z) in descenders(&ui, t[0], text) {
        let mut covered: Vec<(f32, f32)> = auto.iter().map(|d| (d.rect.x.max(a), (d.rect.x + d.rect.width).min(z))).filter(|r| r.1 > r.0).collect();
        covered.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut at = a;
        let mut widest = 0.0f32;
        for (x0, x1) in covered {
            widest = widest.max(x0 - at);
            at = at.max(x1);
        }
        widest = widest.max(z - at);
        assert!(widest >= 1.0, "a gap under the descender at {a}..{z}: {auto:?}");
    }
    let covered: f32 = auto.iter().map(|d| d.rect.width).sum();
    assert!(covered > whole.width * 0.4 && covered < whole.width - 5.0, "{covered} of {}", whole.width);
    // all is the same as auto
    let rects = |l: Vec<Decoration>| l.iter().map(|d| d.rect).collect::<Vec<_>>();
    assert_eq!(rects(lines(&ui, t[2])), rects(auto.clone()));
    // text without descenders: one whole line
    assert_eq!(lines(&ui, t[3]).len(), 1);
}

#[test]
fn a_line_through_is_whole_and_an_overline_above_the_ink_too() {
    let (ui, t) = texts(&[("gjpqy Hx", "text-decoration: line-through"), ("Hello", "text-decoration: overline"), ("Hello", "text-decoration: overline line-through underline")]);
    assert_eq!(lines(&ui, t[0]).len(), 1, "a line through is never cut");
    assert_eq!(lines(&ui, t[1]).len(), 1, "the overline is above the ink of these letters");
    assert_eq!(lines(&ui, t[2]).len(), 3);
}

#[test]
fn offset_thickness_and_position_still_work() {
    let text = "gap quay";
    let (ui, t) = texts(&[
        (text, "text-decoration: underline; text-decoration-skip-ink: none; text-underline-offset: 3px; text-decoration-thickness: 3px"),
        (text, "text-decoration: underline; text-underline-offset: 3px; text-decoration-thickness: 3px"),
        (text, "text-decoration: underline; text-underline-position: under; text-decoration-thickness: 2px"),
        (text, "text-decoration: underline; text-underline-offset: 12px"),
    ]);
    let whole = lines(&ui, t[0])[0].rect;
    let cut = lines(&ui, t[1]);
    assert!(cut.len() > 1 && cut.iter().all(|d| d.rect.y == whole.y && d.rect.height == 3.0), "{cut:?}");
    // under the descenders, or far below them: nothing to skip
    assert_eq!(lines(&ui, t[2]).len(), 1);
    assert_eq!(lines(&ui, t[3]).len(), 1);
}

#[test]
fn dotted_and_double_lines_are_cut_and_a_wave_is_not() {
    let text = "jumpy lines";
    let (mut ui, t) = texts(&[(text, "text-decoration: underline dotted 2px"), (text, "text-decoration: underline double"), (text, "text-decoration: underline wavy 2px")]);
    assert!(lines(&ui, t[0]).len() > 1 && lines(&ui, t[1]).len() > 1);
    assert_eq!(lines(&ui, t[2]).len(), 1, "a wave is whole");
    // the gaps are drawn: two rectangles per piece of the double line
    let dl = ui.display_list().flatten();
    let rects = dl.cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Rect { .. })).count();
    assert!(rects >= lines(&ui, t[1]).len() * 2);
}

/// What a glyph covers is kept: a text laid out again reads no outline.
#[test]
fn the_ink_of_a_glyph_is_kept() {
    let (mut ui, t) = texts(&[("gjpqy gjpqy", "text-decoration: underline; width: 300px")]);
    let kept = ui.frame.ink_entries();
    assert!(kept > 0);
    ui.set_style(t[0], "width: 200px").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.frame.ink_entries(), kept, "the same glyphs at the same size and band");
    // an idle frame makes no lines
    let before = lines(&ui, t[0]);
    ui.update(600.0, 400.0);
    assert_eq!(lines(&ui, t[0]), before);
}

/// A change of `text-decoration-skip-ink` makes the lines again, and an
/// updated UI agrees with one made new.
#[test]
fn a_new_value_makes_the_lines_again() {
    let make = || texts(&[("a gjpqy line", "text-decoration: underline")]);
    let ((mut a, t), (mut b, _)) = (make(), make());
    let cut = lines(&a, t[0]).len();
    for ui in [&mut a, &mut b] {
        ui.set_style(t[0], "text-decoration-skip-ink: none").unwrap();
    }
    a.update(600.0, 400.0);
    b.frame.invalidate();
    b.update(600.0, 400.0);
    crate::incremental_tests::assert_same(&mut a, &mut b, "skip-ink none");
    assert!(lines(&a, t[0]).len() == 1 && cut > 1);
}
