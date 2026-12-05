//! Rich text editing in place (rich/): the model and its markup, typing,
//! caret moves, the selection, each command and its undo, the input
//! method, the clipboard, beforeinput, the Selection API, the signal
//! binding, the cost of an edit in a long document, and random edits
//! compared with a model.

use crate::rich::{Doc, from_markup, to_markup};
use crate::rich::{Pos, Sel};
use crate::{Action, BlockKind, ClipboardRequest, EditKeys, Input, Key, Modifiers, NodeId, PointerButton, TextCommand, TextEditInfo, TextPoint, Ui};
use std::sync::{Arc, Mutex};

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

/// A UI with the HTML preset and an editable `div#ed` holding `content`.
fn editor(content: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    ui.use_html_preset();
    let root = ui.load_markup(&format!(r#"<div><div id="ed" contenteditable="true" on-input="changed" on-selectionchange="moved" style="width: 400px">{content}</div></div>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let ed = ui.find("ed").unwrap();
    assert!(ui.is_contenteditable(ed), "the div is editable");
    (ui, ed)
}

fn markup(ui: &Ui, ed: NodeId) -> String {
    ui.editable_markup(ed).unwrap()
}

fn key(ui: &mut Ui, k: Key, mods: Modifiers) -> Vec<Action> {
    ui.input(Input::Key { key: k, pressed: true, mods })
}

fn typ(ui: &mut Ui, s: &str) -> Vec<Action> {
    ui.input(Input::Text(s.into()))
}

fn cmd(ui: &mut Ui, c: TextCommand) -> Vec<Action> {
    ui.text_edit(&TextEditInfo::new(c)).expect("an editable node has the focus")
}

/// Put the caret at (block, offset) and give the node the focus.
fn caret(ui: &mut Ui, ed: NodeId, block: usize, offset: usize) {
    ui.select_editable_pos(ed, Sel::caret(Pos::new(block, offset)));
}

fn select(ui: &mut Ui, ed: NodeId, a: (usize, usize), b: (usize, usize)) {
    ui.select_editable_pos(ed, Sel { anchor: Pos::new(a.0, a.1), focus: Pos::new(b.0, b.1) });
}

/// The center of a node on screen.
fn center(ui: &Ui, n: NodeId) -> (f32, f32) {
    let r = ui.layout(n).unwrap().rect;
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn type_name(ui: &Ui, n: NodeId) -> String {
    crate::incremental_tests::type_name(ui, n)
}

// ---- the model and its markup ---------------------------------------------

#[test]
fn markup_round_trip() {
    let src = concat!(
        "<h1>Title</h1>",
        "<p>Plain <strong>bold <em>both</em></strong> <u>under</u> <s>gone</s> <code>x()</code> <a href=\"https://a.org/?q=1&amp;r=2\">link</a></p>",
        "<p style=\"text-align: center\">mid<br>line</p>",
        "<blockquote>said</blockquote>",
        "<ul><li>one<ul><li>deep</li></ul></li><li>two</li></ul>",
        "<ol><li>first</li></ol>",
        "<p style=\"padding-inline-start: 40px\">in</p>",
    );
    let blocks = from_markup(src, false);
    let kinds: Vec<BlockKind> = blocks.iter().map(|b| b.kind).collect();
    use BlockKind::*;
    assert_eq!(kinds, [Heading(1), Paragraph, Paragraph, Quote, Bullet, Bullet, Bullet, Numbered, Paragraph]);
    assert_eq!(blocks[5].indent, 1, "the nested item is one level in");
    assert_eq!(blocks[1].text.text, "Plain bold both under gone x() link");
    assert_eq!(blocks[2].text.text, "mid\nline");
    assert_eq!(blocks[8].indent, 1);
    // out and in again: the same blocks, and the same markup
    let out = to_markup(&blocks);
    assert_eq!(from_markup(&out, false), blocks, "{out}");
    assert_eq!(to_markup(&from_markup(&out, false)), out);
    assert!(out.contains("<a href=\"https://a.org/?q=1&amp;r=2\">link</a>"), "{out}");
    assert!(out.contains("<ul><li>one<ul><li>deep</li></ul></li><li>two</li></ul>"), "{out}");
    // plain text: one line per block
    assert_eq!(Doc { blocks: blocks.clone() }.plain_text().lines().count(), 10);
    // HTML of another app: what is known stays, the rest goes
    let other = r#"<html><head><style>p{}</style></head><body><!-- x --><div><span style="font-weight:700">B</span> and <b>b</b></div><table><tr><td>cell</td></tr></table><script>alert(1)</script></body></html>"#;
    let b = from_markup(other, false);
    assert_eq!(b[0].text.text, "B and b");
    assert!(b[0].text.runs.iter().any(|r| r.1.bold));
    assert!(b.iter().any(|x| x.text.text == "cell"));
    assert!(!b.iter().any(|x| x.text.text.contains("alert")));
    // plaintext-only keeps the text only
    let p = from_markup(src, true);
    assert!(p.iter().all(|b| b.kind == Paragraph && b.text.runs.is_empty()));
}

// ---- the nodes ---------------------------------------------------------------

#[test]
fn edits_change_real_nodes() {
    let (mut ui, ed) = editor("<p>Hello <strong>world</strong></p><ul><li>item</li></ul>");
    let nodes = ui.editable_block_nodes(ed).unwrap().to_vec();
    assert_eq!(nodes.len(), 2);
    assert_eq!(type_name(&ui, nodes[0]), "p");
    let kids = ui.context().node(nodes[0]).unwrap().children.clone();
    assert!(kids.iter().any(|&k| type_name(&ui, k) == "strong"), "the bold run is a strong node");
    // the list item's text sits in an li in a ul
    let li = ui.context().node(nodes[1]).unwrap().parent.unwrap();
    assert_eq!(type_name(&ui, li), "li");
    assert_eq!(type_name(&ui, ui.context().node(li).unwrap().parent.unwrap()), "ul");
    // CSS styles the nodes: a rule for strong reaches the bold run
    assert_eq!(markup(&ui, ed), "<p>Hello <strong>world</strong></p><ul><li>item</li></ul>");
    caret(&mut ui, ed, 0, 5);
    cmd(&mut ui, TextCommand::Heading);
    ui.update(800.0, 600.0);
    let nodes = ui.editable_block_nodes(ed).unwrap().to_vec();
    assert_eq!(type_name(&ui, nodes[0]), "h1", "a heading command makes an h1");
    assert_eq!(ui.get(ed, "markup").unwrap().as_str().unwrap(), "<h1>Hello <strong>world</strong></h1><ul><li>item</li></ul>");
}

#[test]
fn without_the_html_preset_core_types_stand_in() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box id="ed" contenteditable="" style="flex-direction: column; width: 300"><text>one</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let ed = ui.find("ed").unwrap();
    assert_eq!(ui.editable_text(ed).unwrap(), "one");
    caret(&mut ui, ed, 0, 3);
    cmd(&mut ui, TextCommand::BulletList);
    select(&mut ui, ed, (0, 0), (0, 3));
    cmd(&mut ui, TextCommand::Underline);
    ui.update(400.0, 300.0);
    let n = ui.editable_block_nodes(ed).unwrap()[0];
    let li = ui.context().node(n).unwrap().parent.unwrap();
    assert_eq!(type_name(&ui, li), "box");
    assert_eq!(ui.get(li, "class").unwrap().as_str().unwrap(), "rf-li");
    assert_eq!(markup(&ui, ed), "<ul><li><u>one</u></li></ul>");
}

// ---- typing ------------------------------------------------------------------

#[test]
fn typing_and_undo() {
    let (mut ui, ed) = editor("<p>ab</p>");
    // a click puts the caret at the end of the text
    let n = ui.editable_block_nodes(ed).unwrap()[0];
    let r = ui.layout(n).unwrap().rect;
    ui.input(Input::PointerDown { x: r.x + r.width - 2.0, y: r.y + r.height / 2.0, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerUp { x: r.x + r.width - 2.0, y: r.y + r.height / 2.0, button: PointerButton::Primary });
    assert_eq!(ui.focused(), Some(ed));
    assert_eq!(ui.editable_selection(None).unwrap().focus_pos, Pos::new(0, 2));
    let out = typ(&mut ui, "c");
    assert!(out.iter().any(|a| a.event == "input" && a.payload.as_str() == Some("insertText")), "{out:?}");
    typ(&mut ui, "d");
    key(&mut ui, Key::Enter, NONE);
    typ(&mut ui, "e");
    assert_eq!(markup(&ui, ed), "<p>abcd</p><p>e</p>");
    // Backspace at the start of a block joins it to the one before
    key(&mut ui, Key::Backspace, NONE);
    key(&mut ui, Key::Backspace, NONE);
    assert_eq!(markup(&ui, ed), "<p>abcd</p>");
    // undo: the joins, the typed e, the new block, then the typing run at once
    key(&mut ui, Key::Char('z'), CTRL);
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(markup(&ui, ed), "<p>abcd</p><p>e</p>");
    key(&mut ui, Key::Char('z'), CTRL);
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(markup(&ui, ed), "<p>abcd</p>");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(markup(&ui, ed), "<p>ab</p>", "typing in one block is one undo step");
    key(&mut ui, Key::Char('y'), CTRL);
    assert_eq!(markup(&ui, ed), "<p>abcd</p>");
    assert!(ui.text_format(Some(ed)).unwrap().can_undo);
}

#[test]
fn enter_in_lists_headings_and_quotes() {
    let (mut ui, ed) = editor("<h2>Head</h2><ul><li>a</li></ul>");
    caret(&mut ui, ed, 0, 4);
    key(&mut ui, Key::Enter, NONE);
    typ(&mut ui, "p");
    assert_eq!(markup(&ui, ed), "<h2>Head</h2><p>p</p><ul><li>a</li></ul>", "after a heading comes a paragraph");
    caret(&mut ui, ed, 2, 1);
    key(&mut ui, Key::Enter, NONE);
    typ(&mut ui, "b");
    assert_eq!(markup(&ui, ed), "<h2>Head</h2><p>p</p><ul><li>a</li><li>b</li></ul>");
    // Tab goes a level in, Enter on an empty item a level out, then out of the list
    key(&mut ui, Key::Tab, NONE);
    assert_eq!(markup(&ui, ed), "<h2>Head</h2><p>p</p><ul><li>a<ul><li>b</li></ul></li></ul>");
    key(&mut ui, Key::Enter, NONE);
    key(&mut ui, Key::Enter, NONE);
    key(&mut ui, Key::Enter, NONE);
    assert_eq!(markup(&ui, ed), "<h2>Head</h2><p>p</p><ul><li>a<ul><li>b</li></ul></li></ul><p></p>");
    // Shift+Enter is a line break in the block
    typ(&mut ui, "x");
    key(&mut ui, Key::Enter, SHIFT);
    typ(&mut ui, "y");
    assert!(markup(&ui, ed).ends_with("<p>x<br>y</p>"), "{}", markup(&ui, ed));
}

// ---- caret moves ---------------------------------------------------------------

#[test]
fn caret_moves_by_character_word_line_and_block() {
    let (mut ui, ed) = editor("<p>one two</p><p>three</p>");
    caret(&mut ui, ed, 0, 0);
    let at = |ui: &Ui| ui.editable_selection(None).unwrap().focus_pos;
    key(&mut ui, Key::Right, NONE);
    assert_eq!(at(&ui), Pos::new(0, 1));
    key(&mut ui, Key::Right, CTRL);
    assert_eq!(at(&ui), Pos::new(0, 3));
    key(&mut ui, Key::End, NONE);
    assert_eq!(at(&ui), Pos::new(0, 7));
    key(&mut ui, Key::Right, NONE);
    assert_eq!(at(&ui), Pos::new(1, 0), "Right at the end of a block goes on into the next");
    key(&mut ui, Key::Left, NONE);
    assert_eq!(at(&ui), Pos::new(0, 7));
    key(&mut ui, Key::Home, NONE);
    assert_eq!(at(&ui), Pos::new(0, 0));
    key(&mut ui, Key::Down, NONE);
    assert_eq!(at(&ui).block, 1, "Down goes into the block below");
    key(&mut ui, Key::Up, NONE);
    assert_eq!(at(&ui), Pos::new(0, 0));
    key(&mut ui, Key::End, CTRL);
    assert_eq!(at(&ui), Pos::new(1, 5));
    key(&mut ui, Key::PageUp, NONE);
    assert_eq!(at(&ui).block, 0);
    // Shift extends the selection over blocks
    key(&mut ui, Key::Home, CTRL);
    key(&mut ui, Key::Down, SHIFT);
    key(&mut ui, Key::End, SHIFT);
    let s = ui.editable_selection(None).unwrap();
    assert_eq!((s.anchor_pos, s.focus_pos), (Pos::new(0, 0), Pos::new(1, 5)));
    assert_eq!(ui.selected_text().unwrap(), "one two\nthree");
}

#[test]
fn caret_moves_in_bidi_text() {
    // a right-to-left block: Left goes on in the text, Right back
    let (mut ui, ed) = editor("<p>abc</p><p dir=\"rtl\">\u{5d0}\u{5d1}\u{5d2} abc</p>");
    ui.update(800.0, 600.0);
    caret(&mut ui, ed, 1, 0);
    let at = |ui: &Ui| ui.editable_selection(None).unwrap().focus_pos;
    key(&mut ui, Key::Left, NONE);
    assert_eq!(at(&ui), Pos::new(1, 2), "one Hebrew letter (2 bytes) on");
    key(&mut ui, Key::Right, NONE);
    assert_eq!(at(&ui), Pos::new(1, 0));
    // in the left-to-right block it is the other way round
    caret(&mut ui, ed, 0, 1);
    key(&mut ui, Key::Left, NONE);
    assert_eq!(at(&ui), Pos::new(0, 0));
    // a character with marks and an emoji family are one step each
    let (mut ui, ed) = editor("<p>e\u{301}\u{1F468}\u{200D}\u{1F469}x</p>");
    caret(&mut ui, ed, 0, 0);
    key(&mut ui, Key::Right, NONE);
    assert_eq!(at(&ui), Pos::new(0, 3));
    key(&mut ui, Key::Right, NONE);
    assert_eq!(at(&ui), Pos::new(0, 14));
    key(&mut ui, Key::Backspace, NONE);
    assert_eq!(ui.editable_text(ed).unwrap(), "e\u{301}x");
}

// ---- the selection ---------------------------------------------------------------

#[test]
fn selection_across_paragraphs_and_spans() {
    let (mut ui, ed) = editor("<p>one <em>two</em></p><p><strong>three</strong> four</p>");
    // a drag from the first block into the second
    let nodes = ui.editable_block_nodes(ed).unwrap().to_vec();
    let r0 = ui.layout(nodes[0]).unwrap().rect;
    let r1 = ui.layout(nodes[1]).unwrap().rect;
    ui.input(Input::PointerDown { x: r0.x + 1.0, y: r0.y + r0.height / 2.0, button: PointerButton::Primary, mods: NONE });
    let moved = ui.input(Input::PointerMove { x: r1.x + r1.width - 1.0, y: r1.y + r1.height / 2.0 });
    ui.input(Input::PointerUp { x: r1.x + r1.width - 1.0, y: r1.y + r1.height / 2.0, button: PointerButton::Primary });
    assert!(moved.iter().any(|a| a.event == "selectionchange"), "{moved:?}");
    let s = ui.editable_selection(Some(ed)).unwrap();
    assert_eq!((s.anchor_pos, s.focus_pos), (Pos::new(0, 0), Pos::new(1, 10)));
    assert_eq!(s.anchor.node, nodes[0]);
    // the selection is drawn: both blocks have a selected part
    assert_eq!(ui.selected_text().unwrap(), "one two\nthree four");
    // typing replaces it, joining the blocks
    select(&mut ui, ed, (0, 4), (1, 5));
    typ(&mut ui, "X");
    assert_eq!(markup(&ui, ed), "<p>one X four</p>");
    // a double click selects a word, a triple click the block
    let (mut ui, ed) = editor("<p>alpha beta</p>");
    let n = ui.editable_block_nodes(ed).unwrap()[0];
    let r = ui.layout(n).unwrap().rect;
    for _ in 0..2 {
        ui.input(Input::PointerDown { x: r.x + 3.0, y: r.y + r.height / 2.0, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerUp { x: r.x + 3.0, y: r.y + r.height / 2.0, button: PointerButton::Primary });
    }
    assert_eq!(ui.selected_text().unwrap(), "alpha");
    ui.input(Input::PointerDown { x: r.x + 3.0, y: r.y + r.height / 2.0, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerUp { x: r.x + 3.0, y: r.y + r.height / 2.0, button: PointerButton::Primary });
    assert_eq!(ui.selected_text().unwrap(), "alpha beta");
}

// ---- commands ------------------------------------------------------------------

#[test]
fn each_command_and_its_undo() {
    let start = "<p>one two</p><p>three</p>";
    let cases: &[(TextCommand, &str)] = &[
        (TextCommand::Bold, "<p><strong>one two</strong></p><p><strong>thr</strong>ee</p>"),
        (TextCommand::Italic, "<p><em>one two</em></p><p><em>thr</em>ee</p>"),
        (TextCommand::Underline, "<p><u>one two</u></p><p><u>thr</u>ee</p>"),
        (TextCommand::Strikethrough, "<p><s>one two</s></p><p><s>thr</s>ee</p>"),
        (TextCommand::Code, "<p><code>one two</code></p><p><code>thr</code>ee</p>"),
        (TextCommand::Heading, "<h1>one two</h1><h1>three</h1>"),
        (TextCommand::Blockquote, "<blockquote>one two</blockquote><blockquote>three</blockquote>"),
        (TextCommand::BulletList, "<ul><li>one two</li><li>three</li></ul>"),
        (TextCommand::NumberedList, "<ol><li>one two</li><li>three</li></ol>"),
        (TextCommand::Indent, "<p style=\"padding-inline-start: 40px\">one two</p><p style=\"padding-inline-start: 40px\">three</p>"),
        (TextCommand::AlignCenter, "<p style=\"text-align: center\">one two</p><p style=\"text-align: center\">three</p>"),
        (TextCommand::AlignEnd, "<p style=\"text-align: end\">one two</p><p style=\"text-align: end\">three</p>"),
        (TextCommand::AlignJustify, "<p style=\"text-align: justify\">one two</p><p style=\"text-align: justify\">three</p>"),
    ];
    for &(c, want) in cases {
        let (mut ui, ed) = editor(start);
        select(&mut ui, ed, (0, 0), (1, 3));
        let out = cmd(&mut ui, c);
        assert!(out.iter().any(|a| a.event == "input"), "{c:?}: {out:?}");
        assert_eq!(markup(&ui, ed), want, "{c:?}");
        // the toolbar sees the state
        let f = ui.text_format(None).unwrap();
        match c {
            TextCommand::Bold => assert!(f.marks.bold),
            TextCommand::Italic => assert!(f.marks.italic),
            TextCommand::Heading => assert_eq!(f.block, BlockKind::Heading(1)),
            TextCommand::BulletList => assert_eq!(f.block, BlockKind::Bullet),
            _ => {}
        }
        cmd(&mut ui, TextCommand::Undo);
        assert_eq!(markup(&ui, ed), start, "undo of {c:?}");
        cmd(&mut ui, TextCommand::Redo);
        assert_eq!(markup(&ui, ed), want, "redo of {c:?}");
        // the same command again turns it off (marks, quotes, lists)
        if matches!(c, TextCommand::Bold | TextCommand::Italic | TextCommand::Blockquote | TextCommand::BulletList) {
            cmd(&mut ui, c);
            assert_eq!(markup(&ui, ed), start, "{c:?} twice");
        }
    }
    // links, remove format, outdent and the other heading levels
    let (mut ui, ed) = editor(start);
    select(&mut ui, ed, (0, 0), (0, 3));
    ui.text_edit(&TextEditInfo { node: Some(ed), command: TextCommand::Link, text: "https://x.org", level: 0 }).unwrap();
    assert_eq!(markup(&ui, ed), "<p><a href=\"https://x.org\">one</a> two</p><p>three</p>");
    assert_eq!(ui.text_format(None).unwrap().marks.link.as_deref(), Some("https://x.org"));
    cmd(&mut ui, TextCommand::Bold);
    cmd(&mut ui, TextCommand::RemoveFormat);
    assert_eq!(markup(&ui, ed), start);
    ui.text_edit(&TextEditInfo { node: Some(ed), command: TextCommand::Heading, text: "", level: 3 }).unwrap();
    assert_eq!(markup(&ui, ed), "<h3>one two</h3><p>three</p>");
    cmd(&mut ui, TextCommand::Paragraph);
    cmd(&mut ui, TextCommand::BulletList);
    cmd(&mut ui, TextCommand::Outdent);
    assert_eq!(markup(&ui, ed), start, "outdent at the first level leaves the list");
    // a caret: Ctrl+B is for the next typed text
    caret(&mut ui, ed, 1, 5);
    key(&mut ui, Key::Char('b'), CTRL);
    assert!(ui.text_format(None).unwrap().marks.bold);
    typ(&mut ui, "!");
    assert_eq!(markup(&ui, ed), "<p>one two</p><p>three<strong>!</strong></p>");
    // the keys of the editors of the web
    select(&mut ui, ed, (0, 0), (0, 3));
    key(&mut ui, Key::Char('i'), CTRL);
    key(&mut ui, Key::Char('2'), Modifiers { alt: true, ..CTRL });
    assert_eq!(markup(&ui, ed), "<h2><em>one</em> two</h2><p>three<strong>!</strong></p>");
}

// ---- the input method -------------------------------------------------------------

#[test]
fn ime_preedit_shows_and_commits() {
    let (mut ui, ed) = editor("<p>ab</p>");
    caret(&mut ui, ed, 0, 1);
    ui.input(Input::ImePreedit("\u{306b}\u{307b}".into()));
    ui.update(800.0, 600.0);
    // the composition shows in the block, the model has none of it
    let n = ui.editable_block_nodes(ed).unwrap()[0];
    assert_eq!(ui.text_content(n).replace(' ', ""), "a\u{306b}\u{307b}b");
    assert_eq!(markup(&ui, ed), "<p>ab</p>");
    assert!(ui.ime_area().is_some(), "the candidate window has a place");
    let out = ui.input(Input::Text("\u{65e5}\u{672c}".into()));
    assert!(out.iter().any(|a| a.payload.as_str() == Some("insertCompositionText")), "{out:?}");
    assert_eq!(markup(&ui, ed), "<p>a\u{65e5}\u{672c}b</p>");
    ui.update(800.0, 600.0);
    assert_eq!(ui.text_content(n).replace(' ', ""), "a\u{65e5}\u{672c}b");
    // an empty preedit takes the composition away
    ui.input(Input::ImePreedit("x".into()));
    ui.input(Input::ImePreedit(String::new()));
    assert_eq!(markup(&ui, ed), "<p>a\u{65e5}\u{672c}b</p>");
    // the input method finishes: the composition stays as typed text
    ui.input(Input::ImePreedit("y".into()));
    let out = ui.input(Input::ImeFinish);
    assert!(out.iter().any(|a| a.payload.as_str() == Some("insertCompositionText")), "{out:?}");
    assert_eq!(markup(&ui, ed), "<p>a\u{65e5}\u{672c}yb</p>");
    assert!(!ui.take_ime_reset(), "the input method ended it itself");
    // the focus goes: the composition stays too, and the input method drops its own
    ui.input(Input::ImePreedit("z".into()));
    ui.focus(None);
    assert_eq!(markup(&ui, ed), "<p>a\u{65e5}\u{672c}yzb</p>");
    assert!(ui.take_ime_reset());
}

// ---- value styles: color, highlight, font size, font ------------------------

fn value(ui: &mut Ui, ed: NodeId, c: TextCommand, text: &str) -> Vec<Action> {
    ui.text_edit(&TextEditInfo { node: Some(ed), command: c, text, level: 0 }).unwrap()
}

#[test]
fn color_highlight_size_and_font_on_the_selection() {
    let (mut ui, ed) = editor("<p>one two three</p>");
    select(&mut ui, ed, (0, 4), (0, 7));
    let out = value(&mut ui, ed, TextCommand::TextColor, "red");
    assert!(out.iter().any(|a| a.payload.as_str() == Some("formatFontColor")), "{out:?}");
    assert_eq!(markup(&ui, ed), "<p>one <span style=\"color: #ff0000\">two</span> three</p>");
    // the nodes: a span with the color
    ui.update(800.0, 600.0);
    let span = ui.select("#ed span").unwrap()[1];
    assert_eq!(ui.get(span, "text").unwrap().as_str(), Some("two"));
    assert_eq!(ui.computed(span, "color"), Some(crate::Value::Color(0xFFFF_0000)));
    value(&mut ui, ed, TextCommand::Highlight, "#ffff00");
    value(&mut ui, ed, TextCommand::FontSize, "18px");
    value(&mut ui, ed, TextCommand::FontFamily, "Georgia, serif");
    let m = "<p>one <span style=\"color: #ff0000; background-color: #ffff00; font-size: 18px; font-family: Georgia, serif\">two</span> three</p>";
    assert_eq!(markup(&ui, ed), m);
    let f = ui.text_format(Some(ed)).unwrap();
    assert_eq!((f.marks.color, f.marks.background, f.marks.font_size, f.marks.font_family.as_deref()), (Some(0xFFFF_0000), Some(0xFFFF_FF00), Some(1800), Some("Georgia, serif")));
    assert_eq!(f.mixed, crate::MixedStyles::default());
    // the highlight toggles: the same color again takes it away
    value(&mut ui, ed, TextCommand::Highlight, "yellow");
    assert!(ui.text_format(Some(ed)).unwrap().marks.background.is_none());
    // an empty value takes a style away; a value that does not parse changes nothing
    value(&mut ui, ed, TextCommand::FontFamily, "");
    assert!(value(&mut ui, ed, TextCommand::TextColor, "not-a-color").is_empty());
    assert!(value(&mut ui, ed, TextCommand::FontSize, "2em").is_empty());
    assert_eq!(markup(&ui, ed), "<p>one <span style=\"color: #ff0000; font-size: 18px\">two</span> three</p>");
    // remove the format takes all of it away
    cmd(&mut ui, TextCommand::RemoveFormat);
    assert_eq!(markup(&ui, ed), "<p>one two three</p>");
}

#[test]
fn a_mixed_color_shows_as_mixed() {
    let (mut ui, ed) = editor("<p><span style=\"color: red\">ab</span>cd<span style=\"color: blue; font-size: 16px\">ef</span></p>");
    // over red and blue: mixed
    select(&mut ui, ed, (0, 0), (0, 6));
    let f = ui.text_format(Some(ed)).unwrap();
    assert!(f.mixed.color && f.mixed.font_size && !f.mixed.background, "{:?}", f.mixed);
    assert_eq!(f.marks.color, None);
    // in the red part: red, not mixed
    select(&mut ui, ed, (0, 0), (0, 2));
    let f = ui.text_format(Some(ed)).unwrap();
    assert_eq!((f.marks.color, f.mixed.color), (Some(0xFFFF_0000), false));
    // the caret after the blue text: typing gives blue in 16px
    caret(&mut ui, ed, 0, 6);
    let f = ui.text_format(Some(ed)).unwrap();
    assert_eq!((f.marks.color, f.marks.font_size), (Some(0xFF00_00FF), Some(1600)));
    typ(&mut ui, "g");
    assert_eq!(markup(&ui, ed), "<p><span style=\"color: #ff0000\">ab</span>cd<span style=\"color: #0000ff; font-size: 16px\">efg</span></p>");
    // a color for the caret goes to the next typed text
    caret(&mut ui, ed, 0, 4);
    value(&mut ui, ed, TextCommand::TextColor, "#00ff00");
    assert_eq!(ui.text_format(Some(ed)).unwrap().marks.color, Some(0xFF00_FF00));
    typ(&mut ui, "X");
    assert_eq!(markup(&ui, ed), "<p><span style=\"color: #ff0000\">ab</span>cd<span style=\"color: #00ff00\">X</span><span style=\"color: #0000ff; font-size: 16px\">efg</span></p>");
}

#[test]
fn color_changes_undo_and_redo_as_one_step() {
    let (mut ui, ed) = editor("<p>one two</p><p>three</p>");
    select(&mut ui, ed, (0, 4), (1, 3));
    // a color picker sends a color for each move: one undo step
    for c in ["#100000", "#200000", "#300000"] {
        value(&mut ui, ed, TextCommand::TextColor, c);
    }
    let colored = "<p>one <span style=\"color: #300000\">two</span></p><p><span style=\"color: #300000\">thr</span>ee</p>";
    assert_eq!(markup(&ui, ed), colored);
    value(&mut ui, ed, TextCommand::Highlight, "#ffff0080");
    let both = "<p>one <span style=\"color: #300000; background-color: #ffff0080\">two</span></p><p><span style=\"color: #300000; background-color: #ffff0080\">thr</span>ee</p>";
    assert_eq!(markup(&ui, ed), both);
    cmd(&mut ui, TextCommand::Undo);
    assert_eq!(markup(&ui, ed), colored, "the highlight is a step of its own");
    cmd(&mut ui, TextCommand::Undo);
    assert_eq!(markup(&ui, ed), "<p>one two</p><p>three</p>", "the three colors are one step");
    cmd(&mut ui, TextCommand::Redo);
    assert_eq!(markup(&ui, ed), colored);
    cmd(&mut ui, TextCommand::Redo);
    assert_eq!(markup(&ui, ed), both);
}

#[test]
fn colors_round_trip_and_come_with_a_paste() {
    // the markup out and in again
    let src = "<p>a <span style=\"color: #e5534b; background-color: #fff3a080; font-size: 13.5px; font-family: &quot;Times New Roman&quot;, serif\"><strong>b</strong></span> c</p>";
    let blocks = from_markup(src, false);
    let a = blocks[0].text.attrs_at(3);
    assert_eq!((a.color, a.background, a.font_size, a.font_family.as_deref(), a.bold), (Some(0xFFE5_534B), Some(0x80FF_F3A0), Some(1350), Some("\"Times New Roman\", serif"), true));
    assert_eq!(to_markup(&blocks), src);
    // the HTML of other apps: mark, font, and styles in pt
    let blocks = from_markup("<p><mark>hi</mark> <font color=\"green\" face=\"Arial\">there</font> <span style=\"font-size: 12pt; background: rgb(0, 0, 255)\">you</span></p>", false);
    let t = &blocks[0].text;
    assert_eq!(t.attrs_at(1).background, Some(0xFFFF_FF00));
    assert_eq!((t.attrs_at(4).color, t.attrs_at(4).font_family.as_deref()), (Some(0xFF00_8000), Some("Arial")));
    assert_eq!((t.attrs_at(11).font_size, t.attrs_at(11).background), (Some(1600), Some(0xFF00_00FF)));
    // a paste keeps the colors; a plain paste does not
    let (mut ui, ed) = editor("<p>x</p>");
    caret(&mut ui, ed, 0, 1);
    ui.paste(Some("red"), Some("<span style=\"color: red\">red</span>"));
    assert_eq!(markup(&ui, ed), "<p>x<span style=\"color: #ff0000\">red</span></p>");
    caret(&mut ui, ed, 0, 0);
    cmd(&mut ui, TextCommand::PastePlain);
    ui.paste(Some("blue"), Some("<span style=\"color: blue\">blue</span>"));
    assert_eq!(markup(&ui, ed), "<p>bluex<span style=\"color: #ff0000\">red</span></p>");
    // the content read from the nodes keeps the colors (no HTML preset)
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><box id="ed" contenteditable="true" style="display: block"><text>a<span style="color: #ff0000; font-size: 20px">b</span></text></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let ed = ui.find("ed").unwrap();
    assert_eq!(markup(&ui, ed), "<p>a<span style=\"color: #ff0000; font-size: 20px\">b</span></p>");
}

// ---- the clipboard ---------------------------------------------------------------

#[test]
fn clipboard_round_trip_with_a_fake_clipboard() {
    let (mut ui, ed) = editor("<p>one <strong>two</strong></p><ul><li>three</li></ul>");
    select(&mut ui, ed, (0, 4), (1, 5));
    key(&mut ui, Key::Char('c'), CTRL);
    let reqs = ui.take_clipboard_requests();
    let ClipboardRequest::Set { clip, .. } = &reqs[0] else { panic!("{reqs:?}") };
    assert_eq!(clip.text, "two\nthree");
    let html = clip.html.clone().unwrap();
    assert_eq!(html, "<p><strong>two</strong></p><ul><li>three</li></ul>");
    // cut, then paste it back where it was: the content is as before
    key(&mut ui, Key::Char('x'), CTRL);
    ui.take_clipboard_requests();
    assert_eq!(markup(&ui, ed), "<p>one&#32;</p>", "a space at the end is kept");
    key(&mut ui, Key::Char('v'), CTRL);
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Paste { primary: false, rich: true }]);
    let out = ui.paste(Some(&clip.text), Some(&html));
    assert!(out.iter().any(|a| a.payload.as_str() == Some("insertFromPaste")));
    assert_eq!(markup(&ui, ed), "<p>one <strong>two</strong></p><ul><li>three</li></ul>");
    // paste as plain text: the styles stay out
    caret(&mut ui, ed, 0, 0);
    key(&mut ui, Key::Char('v'), Modifiers { shift: true, ..CTRL });
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Paste { primary: false, rich: false }]);
    ui.paste(Some("plain"), Some("<b>bold</b>"));
    assert_eq!(markup(&ui, ed), "<p>plainone <strong>two</strong></p><ul><li>three</li></ul>");
    // the edit menu does the same
    select(&mut ui, ed, (0, 0), (0, 5));
    ui.edit_command(crate::EditCommand::Cut);
    assert_eq!(markup(&ui, ed), "<p>one <strong>two</strong></p><ul><li>three</li></ul>");
}

#[test]
fn drop_text_and_drag_the_selection() {
    let (mut ui, ed) = editor("<p>abc def</p><p>ghi</p>");
    let nodes = ui.editable_block_nodes(ed).unwrap().to_vec();
    let r1 = ui.layout(nodes[1]).unwrap().rect;
    // text from another app lands where it is dropped
    let mut out = Vec::new();
    ui.drop(r1.x + r1.width - 1.0, r1.y + r1.height / 2.0, "text/plain".into(), b"!".to_vec(), &mut out);
    assert!(out.iter().any(|a| a.payload.as_str() == Some("insertFromDrop")), "{out:?}");
    assert_eq!(ui.editable_text(ed).unwrap(), "abc def\nghi!");
    // a drag of the selection moves it
    select(&mut ui, ed, (0, 0), (0, 4));
    ui.update(800.0, 600.0);
    let r0 = ui.layout(nodes[0]).unwrap().rect;
    let r1 = ui.layout(ui.editable_block_nodes(ed).unwrap()[1]).unwrap().rect;
    ui.input(Input::PointerDown { x: r0.x + 2.0, y: r0.y + r0.height / 2.0, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerMove { x: r1.x + r1.width - 1.0, y: r1.y + r1.height / 2.0 });
    ui.input(Input::PointerUp { x: r1.x + r1.width - 1.0, y: r1.y + r1.height / 2.0, button: PointerButton::Primary });
    assert_eq!(ui.editable_text(ed).unwrap(), "def\nghi!abc ");
    cmd(&mut ui, TextCommand::Undo);
    cmd(&mut ui, TextCommand::Undo);
    assert_eq!(ui.editable_text(ed).unwrap(), "abc def\nghi!");
}

// ---- beforeinput -------------------------------------------------------------------

#[test]
fn beforeinput_can_cancel() {
    let (mut ui, ed) = editor("<p>ab</p>");
    type Seen = Vec<(String, Option<String>, usize, usize)>;
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let s = seen.clone();
    ui.set_before_input(
        ed,
        Some(Box::new(move |b| {
            s.lock().unwrap().push((b.input_type.name().to_string(), b.data.map(str::to_string), b.target.0.offset, b.target.1.offset));
            // no typing of digits, no bold
            !(b.data.is_some_and(|d| d.chars().all(|c| c.is_ascii_digit())) || b.input_type == crate::EditInputType::FormatBold)
        })),
    );
    caret(&mut ui, ed, 0, 2);
    assert!(typ(&mut ui, "7").is_empty(), "a canceled edit sends no input");
    typ(&mut ui, "c");
    key(&mut ui, Key::Backspace, NONE);
    select(&mut ui, ed, (0, 0), (0, 1));
    cmd(&mut ui, TextCommand::Bold);
    cmd(&mut ui, TextCommand::Italic);
    assert_eq!(markup(&ui, ed), "<p><em>a</em>b</p>");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen[0], ("insertText".into(), Some("7".into()), 2, 2));
    assert_eq!(seen[1], ("insertText".into(), Some("c".into()), 2, 2));
    assert_eq!(seen[2], ("deleteContentBackward".into(), None, 2, 3), "the target range is the character");
    assert_eq!(seen[3].0, "formatBold");
    assert_eq!(seen[4], ("formatItalic".into(), None, 0, 1));
    // the action form of beforeinput comes before input
    let mut ui2 = Ui::with_threads(1);
    let root = ui2.load_markup(r#"<box id="e" contenteditable="true" on-beforeinput="before" on-input="after"><text>x</text></box>"#).unwrap();
    ui2.set_root(root).unwrap();
    ui2.update(300.0, 200.0);
    let e = ui2.find("e").unwrap();
    caret(&mut ui2, e, 0, 1);
    let out = typ(&mut ui2, "y");
    let events: Vec<&str> = out.iter().map(|a| a.event).collect();
    assert_eq!(events, ["beforeinput", "input"]);
}

// ---- the Selection API -----------------------------------------------------------------

#[test]
fn the_selection_api() {
    let (mut ui, ed) = editor("<p>one <strong>two</strong></p><p>three</p>");
    let nodes = ui.editable_block_nodes(ed).unwrap().to_vec();
    // set: by block node and offset
    assert!(ui.select_in_editable(ed, TextPoint { node: nodes[0], offset: 1 }, TextPoint { node: nodes[1], offset: 2 }));
    let s = ui.editable_selection(Some(ed)).unwrap();
    assert_eq!((s.anchor_pos, s.focus_pos), (Pos::new(0, 1), Pos::new(1, 2)));
    assert_eq!((s.anchor, s.focus), (TextPoint { node: nodes[0], offset: 1 }, TextPoint { node: nodes[1], offset: 2 }));
    assert_eq!(ui.focused(), Some(ed), "selecting gives the focus");
    // a span and an offset in its text
    let strong = ui.context().node(nodes[0]).unwrap().children.iter().copied().find(|&k| type_name(&ui, k) == "strong").unwrap();
    assert_eq!(ui.editable_pos(ed, TextPoint { node: strong, offset: 1 }), Some(Pos::new(0, 5)));
    // extend keeps the anchor, collapse goes to one end
    assert!(ui.extend_editable_selection(ed, TextPoint { node: nodes[0], offset: 0 }));
    let s = ui.editable_selection(Some(ed)).unwrap();
    assert_eq!((s.anchor_pos, s.focus_pos), (Pos::new(0, 1), Pos::new(0, 0)));
    ui.select_in_editable(ed, TextPoint { node: nodes[0], offset: 1 }, TextPoint { node: nodes[1], offset: 2 });
    assert!(ui.collapse_editable_selection(ed, true));
    assert!(ui.editable_selection(Some(ed)).unwrap().is_collapsed());
    assert_eq!(ui.editable_selection(Some(ed)).unwrap().focus_pos, Pos::new(1, 2));
    // offsets are clamped and snap to whole characters; a foreign node is refused
    ui.select_in_editable(ed, TextPoint { node: nodes[1], offset: 99 }, TextPoint { node: nodes[1], offset: 99 });
    assert_eq!(ui.editable_selection(Some(ed)).unwrap().focus_pos, Pos::new(1, 5));
    assert!(!ui.select_in_editable(ed, TextPoint { node: ed, offset: 0 }, TextPoint { node: nodes[0], offset: 0 }));
}

// ---- markup, signals, placeholder, accessibility -----------------------------------------

#[test]
fn markup_binds_to_a_signal() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    ui.set_data("doc.body", "<p>from the app</p>");
    let root = ui.load_markup(r#"<div><div id="ed" contenteditable markup={bind doc.body}></div></div>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let ed = ui.find("ed").unwrap();
    assert_eq!(ui.editable_text(ed).unwrap(), "from the app");
    // the user types: the signal follows
    caret(&mut ui, ed, 0, 4);
    typ(&mut ui, "X");
    assert_eq!(ui.data("doc.body").and_then(|v| v.as_str().map(str::to_string)).as_deref(), Some("<p>fromX the app</p>"));
    // the app writes: the content follows (and the undo history starts over)
    ui.set_data("doc.body", "<h1>new</h1>");
    ui.update(600.0, 400.0);
    assert_eq!(markup(&ui, ed), "<h1>new</h1>");
    assert!(!ui.text_format(Some(ed)).unwrap().can_undo);
}

#[test]
fn placeholder_spellcheck_focus_visible_and_accessibility() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    ui.set_stylesheet("app", "#ed:placeholder-shown { background-color: #ff0000 } #ed:focus-visible { border-color: #00ff00 }").unwrap();
    let root = ui.load_markup(r#"<div><div id="ed" contenteditable spellcheck="false" style="border-width: 1px; height: 50px"></div></div>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let ed = ui.find("ed").unwrap();
    assert_eq!(ui.layout(ed).unwrap().style.paint.background, 0xFFFF_0000, "empty: :placeholder-shown");
    assert_eq!(ui.get(ed, "spellcheck").unwrap(), crate::Value::Bool(false));
    // a click focuses it; text fields (and editable nodes) show :focus-visible on a click
    let (x, y) = center(&ui, ed);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    typ(&mut ui, "hi");
    ui.update(600.0, 400.0);
    assert_ne!(ui.layout(ed).unwrap().style.paint.background, 0xFFFF_0000, "not empty any more");
    // a screen reader sees a multiline text box with its value and caret
    let tree = ui.accessibility_tree().expect("a tree");
    let found = find_access(std::slice::from_ref(&tree), ed).expect("the editable node is in the tree");
    assert_eq!(found.role, "textbox");
    assert!(found.multiline);
    assert_eq!(found.value.as_deref(), Some("hi"));
    assert_eq!(found.caret, Some(2));
    assert!(found.focused);
}

fn find_access(list: &[crate::AccessNode], n: NodeId) -> Option<crate::AccessNode> {
    for a in list {
        if a.node == n {
            return Some(a.clone());
        }
        if let Some(f) = find_access(&a.children, n) {
            return Some(f);
        }
    }
    None
}

// ---- cost ---------------------------------------------------------------------------

#[test]
fn an_edit_in_a_long_document_lays_out_one_paragraph() {
    let content: String = (0..1000).map(|i| format!("<p>Paragraph number {i} with some words in it.</p>")).collect();
    let (mut ui, ed) = editor(&content);
    ui.update(800.0, 600.0);
    caret(&mut ui, ed, 500, 3);
    ui.update(800.0, 600.0);
    typ(&mut ui, "x");
    let stats = ui.update(800.0, 600.0);
    assert!(stats.laid_out < 12, "typing laid out {} nodes", stats.laid_out);
    assert!(stats.shaped <= 2, "typing shaped {} texts", stats.shaped);
    // Enter adds one node and lays out little
    key(&mut ui, Key::Enter, NONE);
    let stats = ui.update(800.0, 600.0);
    assert!(stats.laid_out < 20, "Enter laid out {} nodes", stats.laid_out);
    assert_eq!(ui.editable_blocks(ed).unwrap().len(), 1001);
    // idle: nothing to do
    let stats = ui.update(800.0, 600.0);
    assert!(!stats.relayout, "an idle frame does no layout");
}

// ---- random edits ----------------------------------------------------------------------

/// Random edits through the keys and the commands, compared after each
/// one with a model of the plain text (a list of lines) and with the nodes
/// (read back as markup, they give the model's blocks). `RF_SEED` and
/// `RF_CASES` run other cases.
#[test]
fn random_edits_match_a_model() {
    let seed: u64 = rf_util::env::number("RF_SEED").unwrap_or(0xED17_0001);
    let cases: u64 = rf_util::env::number("RF_CASES").unwrap_or(4);
    for case in 0..cases {
        random_case(seed.wrapping_add(case * 7919));
    }
}

fn random_case(seed: u64) {
    let mut r = rf_util::Rng::new(seed);
    let (mut ui, ed) = editor("<p>start</p>");
    let mut lines: Vec<String> = vec!["start".into()];
    // the model's lines before each step, for undo
    let mut history: Vec<Vec<String>> = Vec::new();
    let words = ["a", "bc", " ", "x y", "\u{e9}", "\u{5d0}", "\u{1F600}"];
    for step in 0..120 {
        let blocks = ui.editable_blocks(ed).unwrap().to_vec();
        let pick = |r: &mut rf_util::Rng| {
            let b = r.below(blocks.len());
            let t = &blocks[b].text.text;
            let mut o = r.below(t.len() + 1);
            while !t.is_char_boundary(o) {
                o -= 1;
            }
            Pos::new(b, o)
        };
        let a = pick(&mut r);
        let b = if r.one_in(3) { pick(&mut r) } else { a };
        ui.select_editable_pos(ed, Sel { anchor: a, focus: b });
        let (x, y) = (a.min(b), a.max(b));
        let before = lines.clone();
        // the model's edit: the lines with x..y replaced by `ins`
        let replace = |lines: &mut Vec<String>, ins: &str| {
            let head = lines[x.block][..x.offset].to_string();
            let tail = lines[y.block][y.offset..].to_string();
            let mut new: Vec<String> = format!("{head}{ins}{tail}").split('\n').map(str::to_string).collect();
            let rest = lines.split_off(y.block + 1);
            lines.truncate(x.block);
            lines.append(&mut new);
            lines.extend(rest);
        };
        let op = r.below(10);
        let changed = match op {
            0..=2 => {
                let w = *r.pick(&words);
                typ(&mut ui, w);
                replace(&mut lines, w);
                true
            }
            3 => {
                key(&mut ui, Key::Enter, NONE);
                // (an empty list item or quote goes a level out instead)
                let blk = &blocks[x.block];
                if x == y && blk.text.is_empty() && (blk.kind.is_list() || blk.kind == BlockKind::Quote) {
                    false
                } else {
                    replace(&mut lines, "\n");
                    true
                }
            }
            4 => {
                key(&mut ui, Key::Backspace, NONE);
                let blk = &blocks[x.block];
                if x != y {
                    replace(&mut lines, "");
                    true
                } else if x.offset == 0 {
                    if blk.kind.is_list() || blk.kind == BlockKind::Quote || blk.indent > 0 || x.block == 0 {
                        false
                    } else {
                        let cur = lines.remove(x.block);
                        lines[x.block - 1].push_str(&cur);
                        true
                    }
                } else {
                    let t = &lines[x.block];
                    let p = rf_text::words::prev(t, x.offset);
                    lines[x.block].replace_range(p..x.offset, "");
                    true
                }
            }
            5 => {
                let c = *r.pick(&[TextCommand::Bold, TextCommand::Italic, TextCommand::Code, TextCommand::Underline, TextCommand::RemoveFormat]);
                cmd(&mut ui, c);
                false
            }
            6 => {
                let c = *r.pick(&[TextCommand::BulletList, TextCommand::NumberedList, TextCommand::Blockquote, TextCommand::Heading, TextCommand::Paragraph, TextCommand::Indent, TextCommand::Outdent, TextCommand::AlignCenter]);
                ui.text_edit(&TextEditInfo { node: Some(ed), command: c, text: "", level: 2 }).unwrap();
                false
            }
            7 => {
                // undo goes back to the model before the last step that changed the text
                let can = ui.text_format(Some(ed)).unwrap().can_undo;
                cmd(&mut ui, TextCommand::Undo);
                if can {
                    // a formatting step does not change the text: compare with the content
                    lines = ui.editable_text(ed).unwrap().split('\n').map(str::to_string).collect();
                }
                false
            }
            8 => {
                cmd(&mut ui, TextCommand::Redo);
                lines = ui.editable_text(ed).unwrap().split('\n').map(str::to_string).collect();
                false
            }
            _ => {
                let html = to_markup(&ui.editable_blocks(ed).unwrap()[..1]);
                ui.paste(Some("p"), Some(&html));
                let first = blocks[0].text.text.clone();
                replace(&mut lines, &first);
                true
            }
        };
        if changed {
            history.push(before);
        }
        let text = ui.editable_text(ed).unwrap();
        assert_eq!(text, lines.join("\n"), "seed {seed:#x}, step {step}, op {op}, sel {x:?}..{y:?}");
        // the nodes say what the model says
        ui.update(800.0, 600.0);
        let back = from_markup(&ui.rich_nodes_markup(ed), false);
        let model = ui.editable_blocks(ed).unwrap().to_vec();
        let strip = |v: &[crate::Block]| v.iter().map(|b| (b.kind, b.text.clone())).collect::<Vec<_>>();
        assert_eq!(strip(&back), strip(&model), "seed {seed:#x}, step {step}: the nodes and the model differ");
        // the markup gives the model back (with indents and alignment)
        assert_eq!(from_markup(&to_markup(&model), false), model, "seed {seed:#x}, step {step}: the markup and the model differ");
        assert_eq!(ui.editable_block_nodes(ed).unwrap().len(), model.len());
    }
}

#[test]
fn tab_leaves_and_a_click_on_a_link_places_the_caret() {
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let root = ui.load_markup(r#"<div><div id="ed" contenteditable="true"><p>see <a href="https://x.org">the link</a></p></div><input id="after"></div>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    let ed = ui.find("ed").unwrap();
    let block = ui.editable_block_nodes(ed).unwrap()[0];
    let link = ui.context().node(block).unwrap().children.iter().copied().find(|&k| type_name(&ui, k) == "a").expect("an a node");
    let (x, y) = center(&ui, link);
    let mut out = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: NONE });
    out.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    assert!(!out.iter().any(|a| &*a.name == "link"), "the link is not followed: {out:?}");
    assert_eq!(ui.focused(), Some(ed));
    assert_eq!(ui.editable_selection(None).unwrap().focus_pos.block, 0);
    // Tab outside a list moves the focus on
    key(&mut ui, Key::Tab, NONE);
    assert_eq!(ui.focused(), ui.find("after"));
}
