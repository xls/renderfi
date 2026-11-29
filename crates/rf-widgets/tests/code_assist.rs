//! The code editor's aids for a completion provider: color squares before
//! color values with the color picker, numbers that a drag changes, a
//! picture in the hover tooltip, and docs beside the completion list. All
//! input goes to the headless `Ui`.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, NodeId, Region, Value};
use rf_widgets::code::{self, CodeEvent, CompletionItem, CompletionKind, Completions, HoverPicture, Inline, InlineKind, LineDecorator};
use std::sync::Arc;

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="ed" language="css" on-change="ed.change" on-request="ed.ask" style="flex-grow: 1; font-size: 13"/>
</box>"#;

const SAMPLE: &str = ".card {\n  color: #ff0000;\n  width: 120px;\n  border: 1px solid #00ff0080;\n}\n";

/// `#rrggbb` / `#rrggbbaa` are colors, runs of digits after a space are numbers.
struct Simple;

impl LineDecorator for Simple {
    fn decorate(&self, line: &str, out: &mut Vec<Inline>) {
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'#' {
                let n = b[i + 1..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
                if let Some(c) = renderfi::parse_color(&line[i..i + 1 + n]) {
                    out.push(Inline { start: i, end: i + 1 + n, kind: InlineKind::Color(c) });
                }
                i += n + 1;
            } else if b[i].is_ascii_digit() && b[i - 1] == b' ' {
                let n = b[i..].iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
                out.push(Inline { start: i, end: i + n, kind: InlineKind::Number });
                i += n;
            } else {
                i += 1;
            }
        }
    }
}

fn open(text: &str) -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, text));
    t.update();
    (t, ed)
}

fn text(t: &mut Test, ed: NodeId) -> String {
    code::text(&mut t.ui, ed).unwrap()
}

fn part(t: &mut Test, ed: NodeId, path: &str) -> Region {
    // (a painted frame: the editor knows its rows from its last paint)
    t.ui.prepare_frame(800.0, 600.0);
    t.update();
    let parts = t.ui.regions(ed).unwrap();
    Region::find(&parts, path).unwrap_or_else(|| panic!("no part {path}")).clone()
}

fn middle(r: &Region) -> (f32, f32) {
    (r.rect.x + r.rect.width / 2.0, r.rect.y + r.rect.height / 2.0)
}

#[test]
fn decorations_do_not_change_the_text() {
    let (mut t, ed) = open(SAMPLE);
    code::take_events(&mut t.ui, ed);
    let caret_x = |t: &mut Test, col: usize| {
        let at = code::with_doc(&mut t.ui, ed, |d| d.line_start(1) + col).unwrap();
        code::set_selections(&mut t.ui, ed, &[(at, at)]);
        part(t, ed, "caret:0").rect.x
    };
    let (before_color, after_color) = (caret_x(&mut t, 8), caret_x(&mut t, 12));
    assert!(code::inlines(&mut t.ui, ed, 1).is_empty());
    code::take_events(&mut t.ui, ed);

    code::set_line_decorator(&mut t.ui, ed, Some(Arc::new(Simple)));
    t.update();
    assert_eq!(text(&mut t, ed), SAMPLE, "the text is the same");
    assert!(code::take_events(&mut t.ui, ed).iter().all(|e| !matches!(e, CodeEvent::Change(_) | CodeEvent::Resync)), "no change event");
    assert_eq!(code::inlines(&mut t.ui, ed, 1), [Inline { start: 9, end: 16, kind: InlineKind::Color(0xFFFF_0000) }]);
    assert_eq!(code::inlines(&mut t.ui, ed, 2), [Inline { start: 9, end: 12, kind: InlineKind::Number }]);
    assert_eq!(code::inlines(&mut t.ui, ed, 3).len(), 2);
    assert!(code::inlines(&mut t.ui, ed, 0).is_empty());

    // the square takes room before the value: what is before it stays,
    // what is after it moves right by the square
    let sq = part(&mut t, ed, "swatch:1.0");
    assert_eq!(sq.label, "#ff0000");
    assert_eq!(sq.prop("color").unwrap().value, Value::Color(0xFFFF_0000));
    assert!(sq.rect.width >= 8.0);
    assert_eq!(caret_x(&mut t, 8), before_color);
    assert!((caret_x(&mut t, 12) - (after_color + sq.rect.width)).abs() < 0.01);
    // a click right of the square puts the caret where the text says
    let at_12 = part(&mut t, ed, "caret:0");
    t.click((at_12.rect.x + 1.0, at_12.rect.y + 4.0));
    let line = code::with_doc(&mut t.ui, ed, |d| d.line_start(1)).unwrap();
    assert_eq!(code::selections(&mut t.ui, ed)[0], (line + 12, line + 12));
    // the picture: the square is filled with the color
    let shot = t.screenshot();
    let (x, y) = middle(&sq);
    assert_eq!(shot.pixel(x as u32 - 1, y as u32) & 0x00FF_FFFF, 0x00FF_0000, "a red square");
    // a color with alpha lets the light and dark squares behind it show
    let half = part(&mut t, ed, "swatch:3.1");
    let (x, y) = middle(&half);
    let (a, b) = (shot.pixel(x as u32 - 4, y as u32 - 3), shot.pixel(x as u32 + 1, y as u32 - 3));
    assert_ne!(a, b, "two shades of green over the checkerboard");

    // without the decorator everything is as before
    code::set_line_decorator(&mut t.ui, ed, None);
    assert_eq!(caret_x(&mut t, 12), after_color);
    assert_eq!(text(&mut t, ed), SAMPLE);
}

#[test]
fn a_click_on_a_square_opens_the_picker_which_edits_the_text() {
    let (mut t, ed) = open(SAMPLE);
    code::set_line_decorator(&mut t.ui, ed, Some(Arc::new(Simple)));
    let sq = part(&mut t, ed, "swatch:1.0");
    assert!(t.popup().is_none());
    t.click(middle(&sq));
    t.update();
    let popup = t.popup().expect("the color picker is open");
    let edit = code::color_edit(&mut t.ui, ed).expect("the value is being edited");
    assert_eq!(edit.color, 0xFFFF_0000);
    assert_eq!(text(&mut t, ed), SAMPLE, "opening the picker changes nothing");
    // the popup is under the square
    let pr = t.rect_of(popup);
    assert!(pr.y >= sq.rect.y + sq.rect.height - 1.0 && (pr.x - sq.rect.x).abs() < 40.0, "{pr:?} under {:?}", sq.rect);

    // a press in the hue strip, then a drag in the square: the text follows
    let find = |t: &Test, ty: &str| {
        let ctx = t.ui.context();
        let want = ctx.registry().find(ctx.intern(ty)).unwrap();
        let mut stack = vec![popup];
        while let Some(n) = stack.pop() {
            let node = ctx.node(n).unwrap();
            if node.ty == want {
                return n;
            }
            stack.extend(node.children.iter().copied());
        }
        panic!("no {ty} in the popup");
    };
    let hue = t.rect_of(find(&t, "color-hue"));
    t.click((hue.x + hue.width / 2.0, hue.y + hue.height * (240.0 / 360.0)));
    let after_hue = text(&mut t, ed);
    assert!(after_hue.contains("color: #0000ff;"), "blue now: {after_hue}");
    let sv = t.rect_of(find(&t, "color-sv"));
    t.drag_steps((sv.x + sv.width - 1.0, sv.y + 1.0), (sv.x + sv.width / 2.0, sv.y + sv.height / 2.0), 5);
    let after_drag = text(&mut t, ed);
    assert_ne!(after_drag, after_hue);
    let line = after_drag.lines().nth(1).unwrap().to_string();
    assert!(line.starts_with("  color: #") && line.ends_with(';') && line.len() == "  color: #rrggbb;".len(), "{line}");
    assert!(t.popup().is_some(), "the picker stays open while it edits");
    // the other lines are untouched, and the square shows the new color
    assert_eq!(after_drag.lines().nth(3), SAMPLE.lines().nth(3));
    let now = renderfi::parse_color(line.trim_start_matches("  color: ").trim_end_matches(';')).unwrap();
    assert_eq!(part(&mut t, ed, "swatch:1.0").prop("color").unwrap().value, Value::Color(now));

    // Escape closes the picker; all its picks are one undo step
    t.key(Key::Escape);
    t.update();
    assert!(t.popup().is_none());
    assert!(code::undo(&mut t.ui, ed));
    assert_eq!(text(&mut t, ed), SAMPLE);
    assert!(!code::undo(&mut t.ui, ed), "nothing more to undo");

    // a value with alpha keeps its alpha
    let sq = part(&mut t, ed, "swatch:3.1");
    t.click(middle(&sq));
    t.update();
    assert_eq!(code::color_edit(&mut t.ui, ed).unwrap().color, 0x8000_FF00);
    assert!(code::recolor(&mut t.ui, ed, 0xFF12_3456));
    assert_eq!(text(&mut t, ed).lines().nth(3).unwrap(), "  border: 1px solid #12345680;");
    // typing in the editor ends the picking
    t.key(Key::Escape);
    code::paste(&mut t.ui, ed, "x");
    assert!(code::color_edit(&mut t.ui, ed).is_none());
    assert!(!code::recolor(&mut t.ui, ed, 0xFF00_0000));
}

#[test]
fn the_picker_opens_from_code_for_the_color_at_a_place() {
    let (mut t, ed) = open(SAMPLE);
    code::set_line_decorator(&mut t.ui, ed, Some(Arc::new(Simple)));
    t.update();
    let line = code::with_doc(&mut t.ui, ed, |d| d.line_start(1)).unwrap();
    // no color at the start of the line
    assert!(!code::begin_color_edit(&mut t.ui, ed, line));
    // the end of the value, as after a completion put a color in
    assert!(code::begin_color_edit(&mut t.ui, ed, line + 16));
    t.app.open_code_color(&mut t.ui, ed).unwrap();
    t.update();
    assert!(t.popup().is_some());
    assert!(code::recolor(&mut t.ui, ed, 0xFFAB_CDEF));
    assert_eq!(text(&mut t, ed).lines().nth(1).unwrap(), "  color: #abcdef;");
}

#[test]
fn a_sideways_drag_on_a_number_changes_it() {
    let (mut t, ed) = open(SAMPLE);
    code::set_line_decorator(&mut t.ui, ed, Some(Arc::new(Simple)));
    let n = part(&mut t, ed, "number:2.0");
    assert_eq!(n.label, "120");
    let (x, y) = middle(&n);
    code::take_events(&mut t.ui, ed);
    // four pixels are one step
    t.drag_steps((x, y), (x + 40.0, y), 5);
    assert_eq!(text(&mut t, ed).lines().nth(2).unwrap(), "  width: 130px;");
    assert!(code::take_events(&mut t.ui, ed).iter().any(|e| matches!(e, CodeEvent::Change(_))), "the app hears each change");
    // to the left; the unit stays (later: a press right after is a double click)
    t.advance(1.0);
    let n = part(&mut t, ed, "number:2.0");
    let (x, y) = middle(&n);
    t.drag_steps((x, y), (x - 80.0, y), 6);
    assert_eq!(text(&mut t, ed).lines().nth(2).unwrap(), "  width: 110px;");
    // each drag is one undo step
    assert!(code::undo(&mut t.ui, ed));
    assert_eq!(text(&mut t, ed).lines().nth(2).unwrap(), "  width: 130px;");
    assert!(code::undo(&mut t.ui, ed));
    assert_eq!(text(&mut t, ed), SAMPLE);
    // a click without a drag only puts the caret there
    t.advance(1.0);
    let n = part(&mut t, ed, "number:2.0");
    t.click(middle(&n));
    assert_eq!(text(&mut t, ed), SAMPLE);
    let line = code::with_doc(&mut t.ui, ed, |d| d.line_start(2)).unwrap();
    let caret = code::selections(&mut t.ui, ed)[0];
    assert!(caret.0 == caret.1 && (line + 9..=line + 12).contains(&caret.0), "{caret:?}");
    // a drag that starts beside the number selects text, as always
    t.advance(1.0);
    let (x, y) = middle(&n);
    t.drag_steps((x - 60.0, y), (x - 20.0, y), 4);
    assert_eq!(text(&mut t, ed), SAMPLE);
    let sel = code::selections(&mut t.ui, ed)[0];
    assert_ne!(sel.0, sel.1, "a selection");
    // a read-only editor keeps its numbers
    t.ui.set(ed, "read-only", true).unwrap();
    t.advance(1.0);
    let (x, y) = middle(&part(&mut t, ed, "number:2.0"));
    t.drag_steps((x, y), (x + 40.0, y), 5);
    assert_eq!(text(&mut t, ed), SAMPLE);
}

#[test]
fn a_decimal_number_moves_by_its_last_digit() {
    let (mut t, ed) = open("a {\n  opacity: 0.50;\n}\n");
    code::set_line_decorator(&mut t.ui, ed, Some(Arc::new(Simple)));
    let (x, y) = middle(&part(&mut t, ed, "number:1.0"));
    t.drag_steps((x, y), (x + 20.0, y), 5);
    assert_eq!(text(&mut t, ed).lines().nth(1).unwrap(), "  opacity: 0.55;");
}

#[test]
fn the_hover_tooltip_shows_a_picture() {
    let (mut t, ed) = open(".a { background-image: url(dot) }\n");
    t.ui.set_image("dot", 2, 2, vec![0xFFFF_0000; 4]);
    t.update();
    assert_eq!(code::popups(&mut t.ui, ed).picture, None);
    let before = t.screenshot();
    // the pointer rests on the name, the app answers with the picture
    let r = t.rect_of(ed);
    let (x, y) = (r.x + 260.0, r.y + 8.0);
    t.move_to((x, y));
    for dt in [0.0, 0.6, 0.0] {
        t.ui.set_time(t.ui.now() + dt);
        t.ui.prepare_frame(800.0, 600.0);
        t.frame();
    }
    let asked = code::take_events(&mut t.ui, ed).into_iter().find_map(|e| if let CodeEvent::Hover { offset } = e { Some(offset) } else { None });
    let offset = asked.expect("a hover request");
    let picture = HoverPicture { src: "dot".into(), vector: false, width: 48.0, height: 48.0 };
    code::set_hover_picture(&mut t.ui, ed, (offset.saturating_sub(1), offset + 1), "2 x 2 px, PNG", picture.clone());
    t.update();
    let p = code::popups(&mut t.ui, ed);
    assert_eq!(p.picture, Some(picture));
    assert_eq!(p.hover.as_deref(), Some("2 x 2 px, PNG"));
    // the picture is on screen: a red block under the line
    let shot = t.screenshot();
    let red = |s: &renderfi::Surface| (0..600u32).flat_map(|y| (0..800u32).map(move |x| (x, y))).filter(|&(x, y)| s.pixel(x, y) & 0x00FF_FFFF == 0x00FF_0000).count();
    assert_eq!(red(&before), 0);
    assert!(red(&shot) >= 40 * 40, "the picture is drawn 48 pixels wide: {} red pixels", red(&shot));
    assert_eq!(code::text(&mut t.ui, ed).unwrap(), ".a { background-image: url(dot) }\n");
}

#[test]
fn completion_items_with_docs_and_a_caret_inside() {
    let (mut t, ed) = open("<slider \n");
    let r = t.rect_of(ed);
    t.click((r.x + 300.0, r.y + 5.0));
    code::set_selections(&mut t.ui, ed, &[(8, 8)]);
    t.ui.set(ed, "completion-word-chars", "-").unwrap();
    let items = vec![
        CompletionItem { insert: Some("min-value=\"\"".into()), caret_back: 1, doc: "The least value.".into(), ..CompletionItem::new("min-value", CompletionKind::Field) },
        CompletionItem { doc: "The color of the track.".into(), color: Some(0xFF33_66FF), ..CompletionItem::new("track", CompletionKind::Constant) },
        CompletionItem::new("max", CompletionKind::Field),
    ];
    code::set_completions(&mut t.ui, ed, Some(Completions { items, start: 8, end: None }));
    t.update();
    assert_eq!(code::popups(&mut t.ui, ed).completion_doc, "The least value.", "the doc of the selected item");
    // a dash is part of the word: the list stays open and filters
    t.type_text("min-");
    let p = code::popups(&mut t.ui, ed);
    assert_eq!(p.completions, ["min-value"]);
    // the doc is drawn beside the list, the color item has a square
    let shot = t.screenshot();
    t.key(Key::Enter);
    t.update();
    assert_ne!(shot.pixels().0, t.screenshot().pixels().0);
    assert_eq!(text(&mut t, ed), "<slider min-value=\"\"\n");
    assert_eq!(code::selections(&mut t.ui, ed)[0], (19, 19), "the caret is between the quotes");
    assert!(code::take_events(&mut t.ui, ed).contains(&CodeEvent::CompletionAccepted { index: 0 }));
}
