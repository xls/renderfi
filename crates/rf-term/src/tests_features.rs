//! Tests of reflow, the clipboard, hyperlinks, styled underlines, the
//! kitty keyboard flags, queries, synchronized output, placeholders and
//! selections by word, line and rectangle.

use crate::graphics::base64::encode;
use crate::selection::{Mode, Point, Selection, WORD_CHARS, url_at};
use crate::*;

#[test]
fn word_line_and_block_selections() {
    let mut t = term(12, 4);
    t.feed(b"cd ~/src/a.rs:12 x\r\nnext line\r\nabc");
    let s = &t.screen;
    let n = s.line_number(0);
    let at = |line: u64, col: usize| Point { line, col };
    // a double click: the path with ':' and '/' is one word, across the wrap
    let w = Selection::start(s, at(n, 5), Mode::Words, WORD_CHARS);
    assert_eq!(w.text(s), "~/src/a.rs:12");
    // a click on a space selects the space
    assert_eq!(Selection::start(s, at(n, 2), Mode::Words, WORD_CHARS).ordered(), (at(n, 2), at(n, 3)));
    // dragging by words
    let mut w = Selection::start(s, at(n + 3, 1), Mode::Words, WORD_CHARS);
    w.extend(s, at(n + 2, 1), WORD_CHARS);
    assert_eq!(w.text(s), "next line\nabc");
    // a triple click: the wrapped line is one line
    let l = Selection::start(s, at(n + 2, 0), Mode::Lines, WORD_CHARS);
    assert_eq!(l.text(s), "next line");
    let l = Selection::start(s, at(n, 3), Mode::Lines, WORD_CHARS);
    assert_eq!(l.text(s), "cd ~/src/a.rs:12 x");
    // a rectangle
    let mut b = Selection::start(s, at(n + 2, 1), Mode::Block, WORD_CHARS);
    b.extend(s, at(n + 3, 4), WORD_CHARS);
    assert_eq!(b.cols_on(n + 3, 12), Some((1, 4)));
    assert_eq!(b.text(s), "ext\nbc");
}

#[test]
fn urls_in_plain_text() {
    let mut t = term(40, 3);
    t.feed(b"see (https://example.com/a?b=1). or mailto:x@y.z");
    let s = &t.screen;
    let n = s.line_number(0);
    let (a, b, url) = url_at(s, Point { line: n, col: 12 }).unwrap();
    assert_eq!(url, "https://example.com/a?b=1");
    assert_eq!((a.col, b.col), (5, 30));
    // across the wrap
    assert_eq!(url_at(s, Point { line: n + 1, col: 2 }).unwrap().2, "mailto:x@y.z");
    assert_eq!(url_at(s, Point { line: n, col: 1 }), None);
}

fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(cols, rows, 100)
}

/// All lines (scrollback and screen) with trailing spaces cut.
fn all_lines(t: &Terminal) -> Vec<String> {
    let s = &t.screen;
    let first = s.line_number(0) - s.scrollback_len() as u64;
    (first..first + (s.scrollback_len() + s.rows()) as u64).map(|n| s.line_by_number(n).unwrap().text(0, usize::MAX, true)).collect()
}

fn lines(t: &Terminal) -> Vec<String> {
    (0..t.screen.rows()).map(|y| t.screen.line(y).text(0, t.screen.cols(), true)).collect()
}

#[test]
fn reflow_rewraps_soft_lines_and_keeps_hard_ones() {
    let mut t = term(10, 4);
    t.feed(b"0123456789abcde\r\nhard\r\n$ ");
    assert_eq!(lines(&t), ["0123456789", "abcde", "hard", "$"]);
    assert_eq!(t.screen.cursor(), (2, 3));
    // narrower: the long line takes three rows, the cursor stays after "$ "
    t.screen.resize(5, 4);
    assert_eq!(all_lines(&t), ["01234", "56789", "abcde", "hard", "$"]);
    assert_eq!(lines(&t), ["56789", "abcde", "hard", "$"]);
    assert_eq!(t.screen.cursor(), (2, 3));
    // wider: one row again; the line comes back from the scrollback
    t.screen.resize(20, 4);
    assert_eq!(lines(&t), ["0123456789abcde", "hard", "$", ""]);
    assert_eq!(t.screen.cursor(), (2, 2));
    assert_eq!(t.screen.scrollback_len(), 0);
    // typing goes on where it was
    t.feed(b"ls");
    assert_eq!(lines(&t)[2], "$ ls");
}

#[test]
fn reflow_moves_wide_characters_and_the_pending_wrap() {
    let mut t = term(5, 3);
    t.feed("ab日本".as_bytes());
    // 2 + 2 + 2 cells: the second wide character wrapped, leaving a pad cell
    assert_eq!(lines(&t), ["ab日", "本", ""]);
    t.screen.resize(10, 3);
    assert_eq!(lines(&t), ["ab日本", "", ""]);
    t.screen.resize(3, 3);
    assert_eq!(lines(&t), ["ab", "日", "本"]);
    // a full line with the cursor waiting to wrap
    let mut t = term(4, 2);
    t.feed(b"abcd");
    t.screen.resize(2, 2);
    assert_eq!(lines(&t), ["ab", "cd"]);
    t.feed(b"X");
    assert_eq!(all_lines(&t), ["ab", "cd", "X"]);
}

#[test]
fn reflow_keeps_the_alternate_screen_as_is() {
    let mut t = term(6, 3);
    t.feed(b"abcdefgh\r\n");
    t.feed(b"\x1b[?1049h\x1b[Hxyzuvw");
    t.screen.resize(3, 3);
    // the alternate screen is cut, the primary one reflowed underneath
    assert_eq!(lines(&t), ["xyz", "", ""]);
    t.feed(b"\x1b[?1049l");
    assert_eq!(all_lines(&t), ["abc", "def", "gh", ""]);
}

#[test]
fn reflow_moves_image_anchors() {
    let mut t = term(10, 4);
    t.screen.set_cell_size_px(10.0, 20.0);
    t.feed(b"0123456789ab");
    let png = encode(&[255, 0, 0, 255]);
    t.feed(format!("\x1b_Ga=T,f=32,s=1,v=1,i=1;{png}\x1b\\").as_bytes());
    let p = &t.screen.graphics().placements()[0];
    assert_eq!((p.row, p.col), (1, 2));
    t.screen.resize(4, 4);
    // "0123456789ab" is three rows of 4: the image (offset 12) starts the fourth
    let p = &t.screen.graphics().placements()[0];
    assert_eq!((p.row, p.col), (3, 0));
    assert_eq!(t.screen.cursor(), (1, 3));
}

#[test]
fn osc52_sets_the_clipboard_and_reading_is_off_by_default() {
    let mut t = term(10, 2);
    t.feed(format!("\x1b]52;c;{}\x07", encode("héllo".as_bytes())).as_bytes());
    assert_eq!(t.screen.take_clipboard_requests(), [ClipboardRequest::Set { target: b'c', text: "héllo".into() }]);
    // reading: ignored unless allowed
    t.feed(b"\x1b]52;c;?\x1b\\");
    assert!(t.screen.take_clipboard_requests().is_empty());
    t.screen.set_clipboard_policy(ClipboardPolicy { read: true, ..Default::default() });
    t.feed(b"\x1b]52;p;?\x1b\\");
    assert_eq!(t.screen.take_clipboard_requests(), [ClipboardRequest::Get { target: b'p' }]);
    t.screen.clipboard_reply(b'p', "hi");
    assert_eq!(t.screen.take_responses(), b"\x1b]52;p;aGk=\x1b\\");
    // over the size limit: dropped; a big one within the limit comes whole
    t.screen.set_clipboard_policy(ClipboardPolicy { max_bytes: 10, ..Default::default() });
    t.feed(format!("\x1b]52;c;{}\x07", encode(&[b'x'; 11])).as_bytes());
    assert!(t.screen.take_clipboard_requests().is_empty());
    t.screen.set_clipboard_policy(ClipboardPolicy::default());
    let big = "y".repeat(100_000);
    t.feed(format!("\x1b]52;c;{}\x07", encode(big.as_bytes())).as_bytes());
    assert_eq!(t.screen.take_clipboard_requests(), [ClipboardRequest::Set { target: b'c', text: big }]);
    // writing can be turned off
    t.screen.set_clipboard_policy(ClipboardPolicy { write: false, ..Default::default() });
    t.feed(format!("\x1b]52;c;{}\x07", encode(b"no")).as_bytes());
    assert!(t.screen.take_clipboard_requests().is_empty());
    assert_eq!(lines(&t), ["", ""]);
}

#[test]
fn osc8_hyperlinks() {
    let mut t = term(20, 2);
    t.feed(b"a\x1b]8;;https://example.com/a;b\x1b\\link\x1b]8;;\x1b\\ z");
    let row = t.screen.line(0);
    assert_eq!(t.screen.cell_link(&row.cells[0]), None);
    let (l1, uri) = t.screen.cell_link(&row.cells[1]).unwrap();
    assert_eq!(uri, "https://example.com/a;b");
    assert_eq!(t.screen.cell_link(&row.cells[4]).unwrap().0, l1);
    assert_eq!(t.screen.cell_link(&row.cells[6]), None);
    // SGR reset keeps the link; the same id and URI is the same link
    t.feed(b"\r\n\x1b]8;id=x;file:///tmp\x1b\\a\x1b[0mb\x1b]8;;\x1b\\ \x1b]8;id=x;file:///tmp\x1b\\c");
    let row = t.screen.line(1);
    let l = t.screen.cell_link(&row.cells[0]).unwrap().0;
    assert_eq!(t.screen.cell_link(&row.cells[1]).unwrap().0, l);
    assert_eq!(t.screen.cell_link(&row.cells[3]).unwrap().0, l);
    assert_ne!(l, l1);
}

#[test]
fn links_are_dropped_when_no_cell_uses_them() {
    let mut t = term(10, 2);
    for i in 0..70_000 {
        t.feed(format!("\x1b]8;;http://x/{i}\x1b\\a\x1b]8;;\x1b\\\r").as_bytes());
    }
    let c = t.screen.line(0).cells[0];
    assert_eq!(t.screen.cell_link(&c).unwrap().1, "http://x/69999");
}

#[test]
fn styled_underlines_and_underline_color() {
    let mut t = term(20, 2);
    t.feed(b"\x1b[4:3;58:2::255:0:0mc\x1b[4:4md\x1b[21me\x1b[59;4:5mf\x1b[24mg\x1b[0mh");
    let cells = &t.screen.line(0).cells;
    let ul = |i: usize| cells[i].attr.underline();
    assert_eq!([ul(0), ul(1), ul(2), ul(3), ul(4), ul(5)], [Some(UnderlineStyle::Curly), Some(UnderlineStyle::Dotted), Some(UnderlineStyle::Double), Some(UnderlineStyle::Dashed), None, None]);
    assert_eq!(t.screen.extra(&cells[0].attr).underline, Color::Rgb(255, 0, 0));
    assert_eq!(t.screen.extra(&cells[2].attr).underline, Color::Rgb(255, 0, 0));
    assert_eq!(t.screen.extra(&cells[3].attr).underline, Color::Default);
    t.feed(b"\x1b[58;5;9mi");
    assert_eq!(t.screen.extra(&t.screen.line(0).cells[6].attr).underline, Color::Indexed(9));
}

#[test]
fn keyboard_flags_stack_per_screen() {
    let mut t = term(10, 2);
    t.feed(b"\x1b[?u");
    assert_eq!(t.screen.take_responses(), b"\x1b[?0u");
    t.feed(b"\x1b[>1u\x1b[>11u\x1b[?u");
    assert_eq!(t.screen.take_responses(), b"\x1b[?11u");
    assert_eq!(t.screen.modes.keyboard, 11);
    // the alternate screen has its own flags
    t.feed(b"\x1b[?1049h");
    assert_eq!(t.screen.modes.keyboard, 0);
    t.feed(b"\x1b[=5u\x1b[=2;2u");
    assert_eq!(t.screen.modes.keyboard, 7);
    t.feed(b"\x1b[=1;3u");
    assert_eq!(t.screen.modes.keyboard, 6);
    t.feed(b"\x1b[?1049l");
    assert_eq!(t.screen.modes.keyboard, 11);
    t.feed(b"\x1b[<u");
    assert_eq!(t.screen.modes.keyboard, 1);
    t.feed(b"\x1b[<5u");
    assert_eq!(t.screen.modes.keyboard, 0);
}

#[test]
fn queries() {
    let mut t = term(10, 2);
    // XTVERSION
    t.feed(b"\x1b[>q");
    let r = String::from_utf8(t.screen.take_responses()).unwrap();
    assert!(r.starts_with("\x1bP>|vterm ") && r.ends_with("\x1b\\") && r.contains("kitty"), "{r:?}");
    // DECRQM: synchronized output is known
    t.feed(b"\x1b[?2026$p\x1b[?2026h\x1b[?2026$p\x1b[?9999$p\x1b[4$p");
    assert_eq!(t.screen.take_responses(), b"\x1b[?2026;2$y\x1b[?2026;1$y\x1b[?9999;0$y\x1b[4;2$y");
    assert!(t.screen.modes.synchronized);
    t.feed(b"\x1b[?2026l");
    assert!(!t.screen.modes.synchronized);
    // default colors
    t.screen.set_theme_colors(0x112233, 0xA0B0C0, 0);
    t.feed(b"\x1b]11;?\x1b\\\x1b]10;?\x07");
    assert_eq!(t.screen.take_responses(), b"\x1b]11;rgb:a0a0/b0b0/c0c0\x1b\\\x1b]10;rgb:1111/2222/3333\x07");
    // sixel graphics attributes
    t.feed(b"\x1b[?1;1;0S");
    assert_eq!(t.screen.take_responses(), b"\x1b[?1;0;256S");
    // DECRQSS: neovim checks curly underlines this way
    t.feed(b"\x1b[0m\x1b[1;4:3;31;48:2::1:2:3;58:5:200m\x1bP$qm\x1b\\\x1bP$qr\x1b\\\x1bP$qx\x1b\\");
    assert_eq!(t.screen.take_responses(), b"\x1bP1$r0;1;4:3;31;48:2::1:2:3;58:5:200m\x1b\\\x1bP1$r1;2r\x1b\\\x1bP0$r\x1b\\");
    t.feed(b"\x1b[0m");
    // primary device attributes report sixel (4) after the first value
    t.feed(b"\x1b[c\x1b[5n");
    assert_eq!(t.screen.take_responses(), b"\x1b[?62;4;22c\x1b[0n");
}

#[test]
fn kitty_unicode_placeholders() {
    let mut t = term(10, 4);
    t.screen.set_cell_size_px(10.0, 20.0);
    // a 20x40 image with id 42, a virtual placement of 2x2 cells
    let rgba = [255u8; 20 * 40 * 4];
    t.feed(format!("\x1b_Ga=T,U=1,f=32,s=20,v=40,i=42,c=2,r=2,q=2;{}\x1b\\", encode(&rgba)).as_bytes());
    assert!(t.screen.graphics().placements().is_empty());
    assert_eq!(t.screen.cursor(), (0, 0));
    // id 42 as the foreground color (256 colors); row/column diacritics
    let ph = PLACEHOLDER;
    let (d0, d1) = ('\u{305}', '\u{30D}');
    t.feed(format!("\x1b[38;5;42m{ph}{d0}{d0}{ph}{d0}{d1}\r\n{ph}{d1}{ph}\x1b[39m").as_bytes());
    let p = t.screen.placeholder_placements();
    assert_eq!(p.len(), 2);
    // fitted 1:1: each cell row shows 20 rows of the image
    assert_eq!((p[0].row, p[0].col, p[0].cols, p[0].src), (0, 0, 2, [0, 0, 20, 20]));
    assert_eq!((p[1].row, p[1].col, p[1].cols, p[1].src), (1, 0, 2, [0, 20, 20, 20]));
}
