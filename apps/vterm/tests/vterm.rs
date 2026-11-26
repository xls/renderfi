//! vterm without a window: rendering, row updates, selection, mouse and
//! wheel. The clipboard is never touched: copy and paste are results the
//! app acts on.

use renderfi::Ui;
use rf_term::keys::{Key, Mods, MouseButton};
use vterm::{KeyResult, Vterm, demo};

const W: f32 = 640.0;
const H: f32 = 360.0;

fn setup() -> (Ui, Vterm) {
    let mut ui = Ui::with_threads(1);
    let vt = Vterm::new(&mut ui, W, H);
    (ui, vt)
}

/// Columns of pixels in the cell row `row` whose color is close to `color`.
fn columns_with(s: &renderfi::Surface, vt: &Vterm, row: usize, color: u32) -> Vec<u32> {
    let m = vt.view.metrics().unwrap();
    let close = |p: u32| (0..3).all(|i| ((p >> (i * 8)) & 0xFF).abs_diff((color >> (i * 8)) & 0xFF) < 40);
    let y0 = (6.0 + row as f32 * m.cell_h) as u32;
    (0..s.width()).filter(|&x| (y0..y0 + m.cell_h as u32).any(|y| close(s.pixel(x, y)))).collect()
}

#[test]
fn drops_type_quoted_paths_or_text() {
    use renderfi::Input;
    let (mut ui, mut vt) = setup();
    vt.sync(&mut ui);
    ui.update(W, H);
    let offered = vec!["text/uri-list".to_string(), "UTF8_STRING".to_string()];
    let a = ui.input(Input::DropEnter { x: 100.0, y: 100.0, mimes: offered });
    assert_eq!(a.iter().map(|a| a.event).collect::<Vec<_>>(), ["drop-enter"]);
    // files are taken as a file list, and typed as quoted paths
    assert_eq!(ui.drop_accept().as_deref(), Some("text/uri-list"));
    let data = b"file:///home/me/a.txt\r\nfile:///tmp/my%20notes.txt\r\n".to_vec();
    let a = ui.input(Input::Drop { x: 100.0, y: 100.0, mime: "text/uri-list".into(), data });
    let drop = a.iter().find(|a| a.event == "drop").expect("a drop action");
    assert_eq!(&*drop.name, vterm::dropped::DROP_ACTION);
    let files = ui.drop_data().is_some_and(|(m, _)| m == "text/uri-list");
    let typed = vterm::dropped::dropped_text(drop.payload.as_str().unwrap(), files);
    assert_eq!(typed, "/home/me/a.txt '/tmp/my notes.txt' ");
    // the program gets it as a paste
    assert_eq!(vt.paste(&typed), typed.as_bytes());
}

#[test]
fn renders_the_theme_and_cell_colors() {
    let (mut ui, mut vt) = setup();
    let (cols, rows) = vt.size();
    assert!(cols > 60 && rows > 15, "{cols}x{rows}");
    vt.feed(b"\x1b[41m    \x1b[0m");
    vt.sync(&mut ui);
    let s = ui.render(W as u32, H as u32, 1.0);
    let pal = vt.view.palette().unwrap();
    let m = vt.view.metrics().unwrap();
    // padding and empty cells: the background
    assert_eq!(s.pixel(2, 2), pal.bg);
    assert_eq!(s.pixel(600, 300), pal.bg);
    // a red background cell (ANSI 1 from the theme)
    assert_eq!(s.pixel((8.0 + m.cell_w * 1.5) as u32, (6.0 + m.cell_h * 0.5) as u32), pal.ansi[1]);
    // the block cursor after the 4 cells
    let cursor_x = (8.0 + m.cell_w * 4.5) as u32;
    assert_ne!(s.pixel(cursor_x, (6.0 + m.cell_h * 0.5) as u32), pal.bg);
}

#[test]
fn wide_and_missing_characters_keep_the_grid() {
    let (mut ui, mut vt) = setup();
    let m = vt.view.metrics().unwrap();
    // two wide characters, an emoji (wide, not in the mono font), then a red bar at column 6
    vt.feed("日本😀\x1b[31m|\x1b[0m\r\nabcdef\x1b[31m|".as_bytes());
    vt.sync(&mut ui);
    let s = ui.render(W as u32, H as u32, 1.0);
    let red = vt.view.palette().unwrap().ansi[1];
    for row in 0..2 {
        let xs = columns_with(&s, &vt, row, red);
        assert!(!xs.is_empty(), "row {row}: no red bar");
        let (x0, x1) = (8.0 + 6.0 * m.cell_w, 8.0 + 7.0 * m.cell_w);
        assert!(xs.iter().all(|&x| x as f32 >= x0 - 1.0 && x as f32 <= x1 + 1.0), "row {row}: bar at {xs:?}, cell 6 is {x0}..{x1}");
    }
}

#[test]
fn emoji_sequences_take_two_cells_and_draw_in_colour() {
    // a family, a flag, a thumb with a skin tone, a keycap and a heart with
    // the emoji selector: two cells each, so the red bar is at column 10
    let line = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}\u{1F1E9}\u{1F1EA}\u{1F44D}\u{1F3FD}1\u{FE0F}\u{20E3}\u{2764}\u{FE0F}";
    // the grid holds with any fonts; colour needs an emoji font, which the
    // small test fonts of rf-text stand in for ("the system" here)
    for emoji_font in [false, true] {
        let (mut ui, mut vt) = setup();
        if emoji_font {
            let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/rf-text/tests/fonts"));
            ui.fonts_mut().set_system_fonts(renderfi::rf_text::system::FontIndex::scan(&[dir], None));
        }
        let m = vt.view.metrics().unwrap();
        vt.feed(format!("{line}\x1b[31m|\x1b[0m\r\n0123456789\x1b[31m|").as_bytes());
        assert_eq!(vt.term.screen.cursor(), (11, 1));
        vt.sync(&mut ui);
        let s = ui.render(W as u32, H as u32, 1.0);
        let red = vt.view.palette().unwrap().ansi[1];
        for row in 0..2 {
            // (a red heart is in row 0: only look from column 10 on)
            let (x0, x1) = (8.0 + 10.0 * m.cell_w, 8.0 + 11.0 * m.cell_w);
            let xs: Vec<u32> = columns_with(&s, &vt, row, red).into_iter().filter(|&x| x as f32 >= x0 - 1.0).collect();
            assert!(!xs.is_empty(), "row {row}: no red bar");
            assert!(xs.iter().all(|&x| x as f32 <= x1 + 1.0), "row {row}: bar at {xs:?}, cell 10 is {x0}..{x1}");
        }
        if emoji_font {
            // the family is drawn in colour: many different colours in its two cells
            let (x0, y0) = (8, 6);
            let mut colors: Vec<u32> = (y0..y0 + m.cell_h as u32).flat_map(|y| (x0..x0 + (2.0 * m.cell_w) as u32).map(move |x| (x, y))).map(|(x, y)| s.pixel(x, y) & 0x00F0_F0F0).collect();
            colors.sort_unstable();
            colors.dedup();
            assert!(colors.len() > 12, "{} colours", colors.len());
            // copying gives the sequences back whole
            assert_eq!(vt.term.screen.line(0).text(0, 10, true), line);
        }
    }
}

#[test]
fn bold_and_italic_cells_use_other_faces() {
    let (mut ui, mut vt) = setup();
    vt.feed(b"mmmm \x1b[1mmmmm\x1b[0m \x1b[3mmmmm\x1b[0m");
    vt.sync(&mut ui);
    let s = ui.render(W as u32, H as u32, 1.0);
    let m = vt.view.metrics().unwrap();
    // light pixels of the cells `from..from + 4` of the first row
    let ink = |from: usize| -> u32 {
        let (x0, x1) = ((8.0 + from as f32 * m.cell_w) as u32, (8.0 + (from + 4) as f32 * m.cell_w) as u32);
        (6..6 + m.cell_h as u32).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| (s.pixel(x, y) >> 8) & 0xFF).sum()
    };
    let (regular, bold, italic) = (ink(0), ink(5), ink(10));
    assert!(bold as f32 > regular as f32 * 1.15, "bold {bold}, regular {regular}");
    assert!(italic.abs_diff(regular) < regular / 5, "italic {italic}, regular {regular}");
    // the faces keep the grid: all three words are four cells
    assert_eq!(vt.term.screen.cursor(), (14, 0));
}

#[test]
fn only_changed_rows_are_rebuilt() {
    let (mut ui, mut vt) = setup();
    vt.feed(&demo::shell_session());
    let first = vt.sync(&mut ui);
    assert_eq!(first.rows_changed, vt.size().1);
    ui.update(W, H);
    assert_eq!(vt.sync(&mut ui).rows_changed, 0);
    vt.feed(b"x");
    assert_eq!(vt.sync(&mut ui).rows_changed, 1);
    // a color change of a run is paint only: no relayout
    vt.feed(b"\x1b[2;1H\x1b[33mc");
    assert_eq!(vt.sync(&mut ui).rows_changed, 1);
    ui.update(W, H);
    assert!(ui.stats().relayout);
    vt.feed(b"\x1b[2;1H\x1b[35mc");
    vt.sync(&mut ui);
    ui.update(W, H);
    assert!(!ui.stats().relayout, "only the span color changed");
    // nothing changed: the frame is skipped
    let _ = ui.render(W as u32, H as u32, 1.0);
    vt.sync(&mut ui);
    assert!(!ui.needs_render(W, H));
}

#[test]
fn alternate_screen_and_back() {
    let (mut ui, mut vt) = setup();
    let (cols, rows) = vt.size();
    vt.feed(&demo::shell_session());
    let before: Vec<String> = (0..rows).map(|y| vt.term.screen.line(y).text(0, cols, true)).collect();
    vt.feed(&demo::vim_screen(cols, rows));
    vt.sync(&mut ui);
    assert!(vt.term.screen.is_alt_screen());
    assert!(vt.term.screen.line(rows - 1).text(0, cols, true).contains("INSERT"));
    vt.feed(&demo::vim_exit());
    vt.sync(&mut ui);
    let after: Vec<String> = (0..rows).map(|y| vt.term.screen.line(y).text(0, cols, true)).collect();
    assert_eq!(before, after);
}

#[test]
fn drag_selects_and_ctrl_shift_c_copies() {
    let (mut ui, mut vt) = setup();
    vt.feed(b"hello world\r\nsecond line");
    vt.sync(&mut ui);
    ui.update(W, H);
    let m = vt.view.metrics().unwrap();
    let at = |col: f32, row: f32| (8.0 + col * m.cell_w, 6.0 + (row + 0.5) * m.cell_h);
    let (x, y) = at(6.0, 0.0);
    assert!(vt.pointer_down(&ui, MouseButton::Left, x, y, Mods::default()).is_empty());
    let (x, y) = at(6.0, 1.0);
    vt.pointer_move(&ui, x, y, Mods::default());
    vt.pointer_up(&ui, MouseButton::Left, x, y, Mods::default());
    let ctrl_shift = Mods { ctrl: true, shift: true, ..Mods::default() };
    assert_eq!(vt.key(Key::Char('c'), ctrl_shift), KeyResult::Copy("world\nsecond".into()));
    assert_eq!(vt.key(Key::Char('v'), ctrl_shift), KeyResult::Paste);
    // the selected cells are drawn with the selection color
    vt.sync(&mut ui);
    let s = ui.render(W as u32, H as u32, 1.0);
    let (sx, sy) = at(7.5, 0.0);
    assert_eq!(s.pixel(sx as u32, (sy - m.cell_h * 0.4) as u32), vt.view.palette().unwrap().selection_bg);
    // a click without a drag clears the selection
    vt.pointer_down(&ui, MouseButton::Left, x, y, Mods::default());
    vt.pointer_up(&ui, MouseButton::Left, x, y, Mods::default());
    assert_eq!(vt.key(Key::Char('c'), ctrl_shift), KeyResult::Nothing);
}

#[test]
fn paste_is_bracketed_when_asked() {
    let (_ui, mut vt) = setup();
    assert_eq!(vt.paste("ls\n"), b"ls\r");
    vt.feed(b"\x1b[?2004h");
    assert_eq!(vt.paste("ls\n"), b"\x1b[200~ls\r\x1b[201~");
}

#[test]
fn mouse_reporting_and_wheel() {
    let (mut ui, mut vt) = setup();
    vt.sync(&mut ui);
    ui.update(W, H);
    let m = vt.view.metrics().unwrap();
    let (x, y) = (8.0 + 2.5 * m.cell_w, 6.0 + 3.5 * m.cell_h);
    // the wheel scrolls the history on the primary screen
    for i in 0..100 {
        vt.feed(format!("line {i}\r\n").as_bytes());
    }
    assert!(vt.wheel(&ui, -3.0 * m.cell_h, x, y, Mods::default()).is_empty());
    assert_eq!(vt.term.screen.view_offset(), 3);
    // typing goes back to the live screen
    vt.text("a");
    assert_eq!(vt.term.screen.view_offset(), 0);
    // on the alternate screen the wheel sends arrow keys
    vt.feed(b"\x1b[?1049h");
    assert_eq!(vt.wheel(&ui, 2.0 * m.cell_h, x, y, Mods::default()), b"\x1b[B\x1b[B");
    // a program that asks for the mouse gets SGR reports
    vt.feed(b"\x1b[?1000h\x1b[?1006h");
    assert_eq!(vt.pointer_down(&ui, MouseButton::Left, x, y, Mods::default()), b"\x1b[<0;3;4M");
    assert_eq!(vt.pointer_up(&ui, MouseButton::Left, x, y, Mods::default()), b"\x1b[<0;3;4m");
    assert_eq!(vt.wheel(&ui, -m.cell_h, x, y, Mods::default()), b"\x1b[<64;3;4M");
    // Shift still selects
    let shift = Mods { shift: true, ..Mods::default() };
    assert!(vt.pointer_down(&ui, MouseButton::Left, x, y, shift).is_empty());
}

#[test]
fn resize_changes_the_grid() {
    let (mut ui, mut vt) = setup();
    let (cols, rows) = vt.size();
    let m = vt.view.metrics().unwrap();
    let new = vt.resize(&mut ui, W + 10.0 * m.cell_w, H - 2.0 * m.cell_h).expect("size changed");
    assert_eq!(new, (cols + 10, rows - 2));
    assert_eq!((vt.term.screen.cols(), vt.term.screen.rows()), new);
    assert_eq!(vt.resize(&mut ui, W + 10.0 * m.cell_w, H - 2.0 * m.cell_h), None);
    vt.sync(&mut ui);
    ui.update(W + 10.0 * m.cell_w, H - 2.0 * m.cell_h);
}

#[cfg(target_os = "linux")]
#[test]
fn shell_output_through_a_pty() {
    use rf_term::pty::{Command, Pty, Size};
    use std::io::Read;
    let (mut ui, mut vt) = setup();
    let cmd = Command { program: "sh".into(), args: vec!["-c".into(), "printf '\\033[32mok\\033[0m %s' \"$TERM\"".into()], env: Command::shell("vterm", "test").env, ..Default::default() };
    let pty = Pty::spawn(&cmd, Size { cols: 80, rows: 24, ..Default::default() }).expect("spawn");
    let mut r = pty.reader().unwrap();
    let mut buf = [0u8; 1024];
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        vt.feed(&buf[..n]);
    }
    vt.sync(&mut ui);
    assert_eq!(vt.term.screen.line(0).text(0, 80, true), format!("ok {}", rf_term::terminfo::term()));
    assert_eq!(vt.term.screen.line(0).cells[0].attr.fg, rf_term::Color::Indexed(2));
}

#[test]
fn screen_readers_get_the_screen_as_text() {
    let (mut ui, mut vt) = setup();
    vt.feed(b"$ ls\r\nsrc  docs\r\n$ ");
    vt.sync(&mut ui);
    // no screen reader: nothing is set
    vt.update_access(&mut ui, false);
    ui.update(W, H);
    let dump = ui.dump_accessibility();
    assert!(dump.starts_with("terminal \"Terminal\"") && !dump.contains("value="), "{dump}");
    // with one: the rows are the text, the cursor is the caret
    vt.update_access(&mut ui, true);
    ui.update(W, H);
    let term = ui.accessibility_tree().unwrap();
    assert_eq!(term.role, "terminal");
    let text = term.value.as_deref().unwrap();
    assert!(text.starts_with("$ ls\nsrc  docs\n$ \n"), "{text:?}");
    assert_eq!(term.caret, Some("$ ls\nsrc  docs\n$ ".chars().count()));
    assert!(term.focused && term.children.is_empty(), "the keys go to it; the rows are its text, not children");
}
