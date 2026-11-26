//! Screen tests: escape sequences in, screen contents out.

use crate::selection::{Point, Selection};
use crate::*;

fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(cols, rows, 100)
}

/// The screen as lines with trailing spaces cut.
fn lines(t: &Terminal) -> Vec<String> {
    (0..t.screen.rows()).map(|y| t.screen.line(y).text(0, t.screen.cols(), true)).collect()
}

fn cell(t: &Terminal, x: usize, y: usize) -> Cell {
    t.screen.line(y).cells[x]
}

#[test]
fn text_wraps_and_scrolls_into_scrollback() {
    let mut t = term(5, 3);
    t.feed(b"abcdefgh\r\n12\r\nxy\r\nlast");
    assert_eq!(lines(&t), ["12", "xy", "last"]);
    assert_eq!(t.screen.scrollback_len(), 2);
    // the first line wrapped onto the second
    t.screen.scroll_view(2);
    assert_eq!(t.screen.view_line(0).text(0, 5, true), "abcde");
    assert!(t.screen.view_line(0).wrapped);
    assert_eq!(t.screen.view_line(1).text(0, 5, true), "fgh");
    assert_eq!(t.screen.view_cursor(), None);
    t.screen.reset_view();
    assert_eq!(t.screen.view_cursor(), Some((4, 2)));
}

#[test]
fn pending_wrap_at_last_column() {
    let mut t = term(5, 2);
    t.feed(b"abcde");
    assert_eq!(t.screen.cursor(), (4, 0));
    // CR clears the pending wrap: no new line
    t.feed(b"\rX");
    assert_eq!(lines(&t), ["Xbcde", ""]);
    // without autowrap the last column is overwritten
    t.feed(b"\x1b[?7l\x1b[1;1Habcdefg");
    assert_eq!(lines(&t), ["abcdg", ""]);
}

#[test]
fn sgr_colors_and_flags() {
    let mut t = term(20, 2);
    t.feed(b"\x1b[1;3;4;9;31;42ma\x1b[0m");
    let a = cell(&t, 0, 0).attr;
    assert_eq!(a.fg, Color::Indexed(1));
    assert_eq!(a.bg, Color::Indexed(2));
    assert!(a.has(flags::BOLD) && a.has(flags::ITALIC) && a.has(flags::UNDERLINE) && a.has(flags::STRIKE));
    t.feed(b"\x1b[38;5;208;48;2;10;20;30mb\x1b[38:2::1:2:3;2;7mc\x1b[93;104;22;27md");
    let b = cell(&t, 1, 0).attr;
    assert_eq!(b.fg, Color::Indexed(208));
    assert_eq!(b.bg, Color::Rgb(10, 20, 30));
    let c = cell(&t, 2, 0).attr;
    assert_eq!(c.fg, Color::Rgb(1, 2, 3));
    assert!(c.has(flags::FAINT) && c.has(flags::INVERSE));
    let d = cell(&t, 3, 0).attr;
    assert_eq!((d.fg, d.bg), (Color::Indexed(11), Color::Indexed(12)));
    assert!(!d.has(flags::FAINT) && !d.has(flags::INVERSE));
    t.feed(b"\x1b[39;49;4:0me");
    let e = cell(&t, 4, 0).attr;
    assert_eq!((e.fg, e.bg, e.has(flags::UNDERLINE)), (Color::Default, Color::Default, false));
}

#[test]
fn cursor_movement() {
    let mut t = term(10, 5);
    t.feed(b"\x1b[3;4H");
    assert_eq!(t.screen.cursor(), (3, 2));
    t.feed(b"\x1b[2A\x1b[5C");
    assert_eq!(t.screen.cursor(), (8, 0));
    t.feed(b"\x1b[10B\x1b[20D");
    assert_eq!(t.screen.cursor(), (0, 4));
    t.feed(b"\x1b[7G\x1b[2d");
    assert_eq!(t.screen.cursor(), (6, 1));
    t.feed(b"\x1b[E");
    assert_eq!(t.screen.cursor(), (0, 2));
    t.feed(b"\x1b[99;99H");
    assert_eq!(t.screen.cursor(), (9, 4));
}

#[test]
fn erase_uses_the_current_background() {
    let mut t = term(6, 3);
    t.feed(b"aaaaaa\r\nbbbbbb\r\ncccccc");
    t.feed(b"\x1b[2;3H\x1b[44m\x1b[K");
    assert_eq!(lines(&t), ["aaaaaa", "bb", "cccccc"]);
    assert_eq!(cell(&t, 4, 1).attr.bg, Color::Indexed(4));
    t.feed(b"\x1b[1K");
    assert_eq!(lines(&t), ["aaaaaa", "", "cccccc"]);
    t.feed(b"\x1b[0m\x1b[J");
    assert_eq!(lines(&t), ["aaaaaa", "", ""]);
    t.feed(b"\x1b[1;1Haaaaaa\x1b[1;4H\x1b[1J");
    assert_eq!(lines(&t), ["    aa", "", ""]);
    t.feed(b"xyz\x1b[2J");
    assert_eq!(lines(&t), ["", "", ""]);
    t.feed(b"\x1b[1;1H0123456\x1b[1;2H\x1b[2X");
    assert_eq!(lines(&t), ["0  345", "6", ""]);
}

#[test]
fn insert_and_delete_chars_and_lines() {
    let mut t = term(6, 4);
    t.feed(b"abcdef\x1b[1;3H\x1b[2@");
    assert_eq!(lines(&t)[0], "ab  cd");
    t.feed(b"\x1b[3P");
    assert_eq!(lines(&t)[0], "abd");
    t.feed(b"\x1b[1;1H\x1b[4h12\x1b[4l");
    assert_eq!(lines(&t)[0], "12abd");
    let mut t = term(3, 4);
    t.feed(b"1\r\n2\r\n3\r\n4\x1b[2;1H\x1b[L");
    assert_eq!(lines(&t), ["1", "", "2", "3"]);
    t.feed(b"\x1b[2M");
    assert_eq!(lines(&t), ["1", "3", "", ""]);
}

#[test]
fn scroll_region() {
    let mut t = term(3, 5);
    t.feed(b"1\r\n2\r\n3\r\n4\r\n5");
    // region rows 2-4: a line feed at row 4 scrolls only rows 2-4
    t.feed(b"\x1b[2;4r\x1b[4;1H\nX");
    assert_eq!(lines(&t), ["1", "3", "4", "X", "5"]);
    // reverse index at the top margin scrolls down
    t.feed(b"\x1b[2;1H\x1bMY");
    assert_eq!(lines(&t), ["1", "Y", "3", "4", "5"]);
    // SU and SD
    t.feed(b"\x1b[S");
    assert_eq!(lines(&t), ["1", "3", "4", "", "5"]);
    t.feed(b"\x1b[2T");
    assert_eq!(lines(&t), ["1", "", "", "3", "5"]);
    // no scrollback from a partial region
    assert_eq!(t.screen.scrollback_len(), 0);
}

#[test]
fn origin_mode() {
    let mut t = term(5, 5);
    t.feed(b"\x1b[2;4r\x1b[?6h\x1b[1;1HA\x1b[9;1HB");
    assert_eq!(lines(&t), ["", "A", "", "B", ""]);
    t.feed(b"\x1b[6n");
    assert_eq!(t.screen.take_responses(), b"\x1b[3;2R");
    t.feed(b"\x1b[?6l\x1b[1;1HC");
    assert_eq!(lines(&t)[0], "C");
}

#[test]
fn alternate_screen_keeps_the_primary_screen() {
    let mut t = term(8, 3);
    t.feed(b"shell$ \x1b[?1049h");
    assert!(t.screen.is_alt_screen());
    assert_eq!(lines(&t), ["", "", ""]);
    t.feed(b"\x1b[2;2Hvim");
    assert_eq!(lines(&t), ["", " vim", ""]);
    t.feed(b"\x1b[?1049l");
    assert!(!t.screen.is_alt_screen());
    assert_eq!(lines(&t), ["shell$", "", ""]);
    assert_eq!(t.screen.cursor(), (7, 0));
    // the alternate screen has no scrollback
    t.feed(b"\x1b[?1049h1\r\n2\r\n3\r\n4\r\n");
    assert_eq!(t.screen.scrollback_len(), 0);
}

#[test]
fn scrollback_limit() {
    let mut t = Terminal::new(4, 2, 3);
    for i in 0..10 {
        t.feed(format!("{i}\r\n").as_bytes());
    }
    assert_eq!(t.screen.scrollback_len(), 3);
    t.screen.scroll_view(100);
    assert_eq!(t.screen.view_offset(), 3);
    assert_eq!(t.screen.view_line(0).text(0, 4, true), "6");
    // ED 3 clears the scrollback
    t.feed(b"\x1b[3J");
    assert_eq!(t.screen.scrollback_len(), 0);
    assert_eq!(t.screen.view_offset(), 0);
}

#[test]
fn wide_characters_take_two_cells() {
    let mut t = term(6, 2);
    t.feed("日本x".as_bytes());
    assert_eq!(t.screen.cursor(), (5, 0));
    assert!(cell(&t, 0, 0).attr.has(flags::WIDE));
    assert!(cell(&t, 1, 0).attr.has(flags::SPACER));
    assert_eq!(cell(&t, 2, 0).ch, '本');
    assert_eq!(lines(&t)[0], "日本x");
    // a wide char does not fit in the last column: it wraps
    t.feed("語".as_bytes());
    assert_eq!(lines(&t), ["日本x", "語"]);
    // overwriting half of a wide char clears the other half
    t.feed(b"\x1b[1;2Hz");
    assert_eq!(lines(&t)[0], " z本x");
    assert!(!cell(&t, 0, 0).attr.has(flags::WIDE));
    // deleting a char that cuts a wide char
    t.feed(b"\x1b[1;3H\x1b[P");
    assert_eq!(lines(&t)[0], " z x");
    // a combining mark joins the cell of its letter, emoji are wide
    t.feed("\x1b[2;1H\x1b[2Ke\u{301}😀".as_bytes());
    assert_eq!(lines(&t)[1], "e\u{301}😀");
    assert_eq!(t.screen.cursor(), (3, 1));
}

#[test]
fn grapheme_clusters_share_a_cell() {
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    let mut t = term(20, 3);
    let width = |t: &Terminal, x: usize, y: usize| if cell(t, x, y).attr.has(flags::WIDE) { 2 } else { 1 };
    let text = |t: &Terminal, x: usize, y: usize| {
        let row = t.screen.line(y);
        row.cluster(&row.cells[x]).map(str::to_string)
    };
    // the first character of a cell, also when it holds a cluster
    let first = |t: &Terminal, x: usize, y: usize| t.screen.line(y).first_char(&cell(t, x, y));
    // a family is one cluster in two cells
    t.feed(format!("a{family}b").as_bytes());
    assert_eq!(lines(&t)[0], format!("a{family}b"));
    assert_eq!((first(&t, 1, 0), width(&t, 1, 0)), ('\u{1F468}', 2));
    assert!(cell(&t, 1, 0).attr.has(flags::CLUSTER) && !cell(&t, 0, 0).attr.has(flags::CLUSTER));
    assert_eq!(text(&t, 1, 0).as_deref(), Some(family));
    assert!(cell(&t, 2, 0).attr.has(flags::SPACER));
    assert_eq!((cell(&t, 3, 0).ch, t.screen.cursor()), ('b', (4, 0)));
    assert_eq!(text(&t, 0, 0), None, "a plain cell has no cluster text");
    // a skin tone and a flag: two cells each
    t.feed("\r\n\u{1F44D}\u{1F3FD}\u{1F1E9}\u{1F1EA}\u{1F1EF}\u{1F1F5}x".as_bytes());
    assert_eq!(text(&t, 0, 1).as_deref(), Some("\u{1F44D}\u{1F3FD}"));
    assert_eq!(text(&t, 2, 1).as_deref(), Some("\u{1F1E9}\u{1F1EA}"), "two regional indicators make one flag");
    assert_eq!(text(&t, 4, 1).as_deref(), Some("\u{1F1EF}\u{1F1F5}"));
    assert_eq!((width(&t, 2, 1), width(&t, 4, 1)), (2, 2));
    assert_eq!((cell(&t, 6, 1).ch, t.screen.cursor()), ('x', (7, 1)));
    // U+FE0F makes a text symbol an emoji: the heart grows to two cells;
    // a keycap is two cells too; U+FE0E keeps the symbol narrow
    t.feed("\r\n\u{2764}\u{FE0F}1\u{FE0F}\u{20E3}\u{2764}\u{FE0E}y".as_bytes());
    assert_eq!((width(&t, 0, 2), text(&t, 0, 2).as_deref()), (2, Some("\u{2764}\u{FE0F}")));
    assert_eq!((first(&t, 2, 2), width(&t, 2, 2)), ('1', 2));
    assert_eq!(text(&t, 2, 2).as_deref(), Some("1\u{FE0F}\u{20E3}"));
    assert_eq!((first(&t, 4, 2), width(&t, 4, 2)), ('\u{2764}', 1));
    assert_eq!((cell(&t, 5, 2).ch, t.screen.cursor()), ('y', (6, 2)));
    // a selection copies whole clusters
    assert_eq!(lines(&t)[2], "\u{2764}\u{FE0F}1\u{FE0F}\u{20E3}\u{2764}\u{FE0E}y");

    // a mark after a cursor move has nothing to join: dropped, as before
    let mut t = term(10, 2);
    t.feed("e\x1b[1;5H\u{301}z".as_bytes());
    assert_eq!(lines(&t)[0], "e   z");
    // overwriting a cluster cell leaves a plain cell
    t.feed("\x1b[1;1Ha\u{308}\x1b[1;1Hb".as_bytes());
    assert_eq!((cell(&t, 0, 0).ch, cell(&t, 0, 0).attr.has(flags::CLUSTER)), ('b', false));
    // a cell stays 16 bytes
    assert_eq!(std::mem::size_of::<Cell>(), 16);
    // an emoji that grows at the right edge wraps the next character
    let mut t = term(4, 2);
    t.feed("ab\u{2764}\u{FE0F}c".as_bytes());
    assert_eq!(lines(&t), ["ab\u{2764}\u{FE0F}", "c"]);
    // in the last column there is no room to grow: it stays narrow
    let mut t = term(3, 2);
    t.feed("ab\u{2764}\u{FE0F}c".as_bytes());
    assert_eq!(width(&t, 2, 0), 1);
    assert_eq!(lines(&t), ["ab\u{2764}\u{FE0F}", "c"]);
    // a line that is rewritten for ever does not pile up cluster texts
    let mut t = term(8, 1);
    for i in 0..2000 {
        t.feed(format!("\re\u{301}{}", i % 10).as_bytes());
    }
    assert!(t.screen.line(0).clusters().len() < 40, "{}", t.screen.line(0).clusters().len());
    assert_eq!(lines(&t)[0], "e\u{301}9");
}

#[test]
fn tabs() {
    let mut t = term(20, 2);
    t.feed(b"a\tb\tc");
    assert_eq!(lines(&t)[0], "a       b       c");
    t.feed(b"\x1b[3g\x1b[1;4H\x1bH\r\tX");
    assert_eq!(lines(&t)[0], "a  X    b       c");
    t.feed(b"\x1b[1;20H\x1b[Z");
    assert_eq!(t.screen.cursor(), (3, 0));
    t.feed(b"\x1b[Z");
    assert_eq!(t.screen.cursor(), (0, 0));
    t.feed(b"\x1b[1;1H\x1b[I\x1b[I");
    assert_eq!(t.screen.cursor(), (19, 0));
}

#[test]
fn save_and_restore_cursor() {
    let mut t = term(10, 3);
    t.feed(b"\x1b[2;3H\x1b[31m\x1b7\x1b[0m\x1b[1;1H\x1b8x");
    assert_eq!(t.screen.cursor(), (3, 1));
    assert_eq!(cell(&t, 2, 1).attr.fg, Color::Indexed(1));
    t.feed(b"\x1b[3;5H\x1b[s\x1b[H\x1b[u");
    assert_eq!(t.screen.cursor(), (4, 2));
}

#[test]
fn modes_and_title() {
    let mut t = term(10, 3);
    t.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?25l\x1b[5 q");
    let m = t.screen.modes;
    assert!(m.app_cursor && m.bracketed_paste && m.mouse_sgr && !m.cursor_visible);
    assert_eq!(m.mouse, MouseMode::Drag);
    assert_eq!((m.cursor_shape, m.cursor_blink), (CursorShape::Bar, true));
    assert_eq!(t.screen.view_cursor(), None);
    t.feed(b"\x1b]0;hello; world\x07");
    assert_eq!(t.screen.take_title(), Some("hello; world"));
    assert_eq!(t.screen.take_title(), None);
    t.feed(b"\x1b]2;two\x1b\\");
    assert_eq!(t.screen.title(), "two");
    t.feed(b"\x1b[?1l\x1b[?2004l\x1b[?1002l");
    let m = t.screen.modes;
    assert!(!m.app_cursor && !m.bracketed_paste);
    assert_eq!(m.mouse, MouseMode::Off);
    t.feed(b"\x07");
    assert!(t.screen.take_bell());
}

#[test]
fn device_reports() {
    let mut t = term(10, 3);
    t.feed(b"\x1b[c\x1b[>c\x1b[5n\x1b[2;3H\x1b[6n");
    assert_eq!(t.screen.take_responses(), b"\x1b[?62;4;22c\x1b[>1;10;0c\x1b[0n\x1b[2;3R");
}

#[test]
fn line_drawing_charset_and_repeat() {
    let mut t = term(10, 2);
    t.feed(b"\x1b(0lqqk\x1b(B x\x1b[3b");
    assert_eq!(lines(&t)[0], "┌──┐ xxxx");
    // SO/SI switch to G1
    t.feed(b"\r\n\x1b)0a\x0eq\x0fq");
    assert_eq!(lines(&t)[1], "a─q");
}

#[test]
fn reset() {
    let mut t = term(5, 2);
    t.feed(b"\x1b[31mab\x1b[?1049h\x1b[2;4r\x1bc");
    assert!(!t.screen.is_alt_screen());
    assert_eq!(lines(&t), ["", ""]);
    assert_eq!(t.screen.attr(), Attr::default());
    t.feed(b"\x1b#8");
    assert_eq!(lines(&t), ["EEEEE", "EEEEE"]);
}

#[test]
fn resize_keeps_the_cursor_line() {
    let mut t = term(10, 4);
    t.feed(b"1\r\n2\r\n3\r\n4");
    t.screen.resize(6, 2);
    assert_eq!(lines(&t), ["3", "4"]);
    assert_eq!(t.screen.cursor(), (1, 1));
    assert_eq!(t.screen.scrollback_len(), 2);
    // growing brings lines back from the scrollback
    t.screen.resize(8, 4);
    assert_eq!(lines(&t), ["1", "2", "3", "4"]);
    assert_eq!(t.screen.cursor(), (1, 3));
    // empty lines below the cursor go first
    let mut t = term(5, 4);
    t.feed(b"a");
    t.screen.resize(5, 2);
    assert_eq!(lines(&t), ["a", ""]);
    assert_eq!(t.screen.scrollback_len(), 0);
}

#[test]
fn selection_text_follows_lines_into_scrollback() {
    let mut t = term(6, 3);
    t.feed(b"hello world\r\nnext");
    // "hello " wrapped to "world": select from 'l' on the first line to "ne"
    let n0 = t.screen.line_number(0);
    let mut sel = Selection::new(Point { line: n0, col: 2 });
    sel.head = Point { line: n0 + 2, col: 2 };
    assert_eq!(sel.text(&t.screen), "llo world\nne");
    // scroll the text up: the selection still covers the same text
    t.feed(b"\r\n\r\n\r\n");
    assert_eq!(sel.text(&t.screen), "llo world\nne");
    assert_eq!(t.screen.view_row_of(n0), None);
    assert_eq!(sel.cols_on(n0, 6), Some((2, 6)));
    assert_eq!(sel.cols_on(n0 + 1, 6), Some((0, 6)));
    assert_eq!(sel.cols_on(n0 + 3, 6), None);
}

#[test]
fn byte_stream_split_anywhere_gives_the_same_screen() {
    let stream = "\x1b[1;32mgreen\x1b[0m 日本 \x1b[38;2;1;2;3mx\x1b]0;t\x07\x1b[2;1Hline".as_bytes();
    let mut whole = term(20, 3);
    whole.feed(stream);
    let mut split = term(20, 3);
    for b in stream {
        split.feed(std::slice::from_ref(b));
    }
    assert_eq!(lines(&whole), lines(&split));
    for y in 0..3 {
        assert_eq!(whole.screen.line(y), split.screen.line(y));
    }
}
