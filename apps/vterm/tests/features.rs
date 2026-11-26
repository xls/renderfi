//! vterm features without a window: selection by word, line and rectangle,
//! the clipboard (OSC 52, through a fake: only requests come out), links,
//! the kitty keyboard protocol, the input method, styled underlines,
//! synchronized output, reflow and image placeholders. Nothing here
//! touches the real clipboard or opens a link.

use renderfi::Ui;
use rf_term::keys::{Key, KeyAction, Mods, MouseButton};
use std::time::Duration;
use vterm::{KeyResult, Request, Settings, Vterm};

const W: f32 = 640.0;
const H: f32 = 360.0;

fn setup() -> (Ui, Vterm) {
    let mut ui = Ui::with_threads(1);
    let mut vt = Vterm::new(&mut ui, W, H);
    vt.sync(&mut ui);
    ui.update(W, H);
    (ui, vt)
}

/// The middle of cell (col, row), logical pixels.
fn at(vt: &Vterm, col: f32, row: f32) -> (f32, f32) {
    let m = vt.view.metrics().unwrap();
    (8.0 + (col + 0.5) * m.cell_w, 6.0 + (row + 0.5) * m.cell_h)
}

const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, logo: false };
const SHIFT: Mods = Mods { shift: true, ..NONE };
const CTRL: Mods = Mods { ctrl: true, ..NONE };
const ALT: Mods = Mods { alt: true, ..NONE };

fn click(ui: &Ui, vt: &mut Vterm, col: f32, row: f32, mods: Mods) {
    let (x, y) = at(vt, col, row);
    vt.pointer_down(ui, MouseButton::Left, x, y, mods);
    vt.pointer_up(ui, MouseButton::Left, x, y, mods);
}

#[test]
fn double_and_triple_click_alt_drag_and_shift_click() {
    let (ui, mut vt) = setup();
    vt.feed(b"open ~/src/main.rs:42 now\r\nsecond line here");
    // double click: a word with path characters
    click(&ui, &mut vt, 8.0, 0.0, NONE);
    click(&ui, &mut vt, 8.0, 0.0, NONE);
    assert_eq!(vt.selected_text().as_deref(), Some("~/src/main.rs:42"));
    // triple click: the line
    click(&ui, &mut vt, 8.0, 0.0, NONE);
    assert_eq!(vt.selected_text().as_deref(), Some("open ~/src/main.rs:42 now"));
    // Shift+click extends (by lines, the mode of the selection)
    std::thread::sleep(Duration::from_millis(450));
    click(&ui, &mut vt, 2.0, 1.0, SHIFT);
    assert_eq!(vt.selected_text().as_deref(), Some("open ~/src/main.rs:42 now\nsecond line here"));
    // Alt+drag: a rectangle
    std::thread::sleep(Duration::from_millis(450));
    let (x0, y0) = at(&vt, 1.0, 0.0);
    let (x1, y1) = at(&vt, 4.0, 1.0);
    vt.pointer_down(&ui, MouseButton::Left, x0 - 2.0, y0, ALT);
    vt.pointer_move(&ui, x1 - 2.0, y1, ALT);
    vt.pointer_up(&ui, MouseButton::Left, x1 - 2.0, y1, ALT);
    assert_eq!(vt.selected_text().as_deref(), Some("pen\neco"));
    // a custom word character set: '/' ends words
    vt.set_settings(Settings { word_chars: "-_".into(), ..Settings::default() });
    std::thread::sleep(Duration::from_millis(450));
    click(&ui, &mut vt, 12.0, 0.0, NONE);
    click(&ui, &mut vt, 12.0, 0.0, NONE);
    assert_eq!(vt.selected_text().as_deref(), Some("main"));
}

#[test]
fn shift_selects_while_the_program_has_the_mouse() {
    let (ui, mut vt) = setup();
    vt.feed(b"hello world\x1b[?1000h\x1b[?1006h");
    let (x, y) = at(&vt, 1.0, 0.0);
    assert!(!vt.pointer_down(&ui, MouseButton::Left, x, y, NONE).is_empty());
    vt.pointer_up(&ui, MouseButton::Left, x, y, NONE);
    std::thread::sleep(Duration::from_millis(450));
    assert!(vt.pointer_down(&ui, MouseButton::Left, x, y, SHIFT).is_empty());
    assert!(vt.pointer_down(&ui, MouseButton::Left, x, y, SHIFT).is_empty());
    assert_eq!(vt.selected_text().as_deref(), Some("hello"));
}

#[test]
fn osc52_goes_through_requests_and_reading_is_off_by_default() {
    let (_ui, mut vt) = setup();
    vt.feed(b"\x1b]52;c;aGVsbG8=\x07");
    assert_eq!(vt.take_requests(), [Request::SetClipboard { text: "hello".into(), primary: false }]);
    vt.feed(b"\x1b]52;p;aGk=\x07");
    assert_eq!(vt.take_requests(), [Request::SetClipboard { text: "hi".into(), primary: true }]);
    // a read is ignored by default
    assert!(vt.feed(b"\x1b]52;c;?\x07").is_empty());
    assert!(vt.take_requests().is_empty());
    // allowed: the app is asked, and the answer goes back in order with a paste
    vt.set_settings(Settings { clipboard: rf_term::ClipboardPolicy { read: true, ..Default::default() }, ..Settings::default() });
    let ctrl_shift = Mods { ctrl: true, shift: true, ..NONE };
    assert_eq!(vt.key(Key::Char('v'), ctrl_shift), KeyResult::Paste);
    vt.feed(b"\x1b]52;c;?\x07");
    assert_eq!(vt.take_requests(), [Request::ReadClipboard]);
    assert_eq!(vt.clipboard_text(Some("pasted")), b"pasted");
    assert_eq!(vt.clipboard_text(Some("hi")), b"\x1b]52;c;aGk=\x1b\\");
    assert!(vt.clipboard_text(Some("nobody asked")).is_empty());
}

#[test]
fn links_hover_and_ctrl_click() {
    let (mut ui, mut vt) = setup();
    vt.feed(b"\x1b]8;;https://example.com/\x1b\\a link\x1b]8;;\x1b\\ and http://plain.example/x.");
    vt.sync(&mut ui);
    ui.update(W, H);
    let before = ui.render(W as u32, H as u32, 1.0);
    // hovering an OSC 8 link underlines it
    let (x, y) = at(&vt, 2.0, 0.0);
    vt.pointer_move(&ui, x, y, NONE);
    assert_eq!(vt.hover().map(|h| h.url.as_str()), Some("https://example.com/"));
    vt.sync(&mut ui);
    let after = ui.render(W as u32, H as u32, 1.0);
    let m = vt.view.metrics().unwrap();
    let changed = (8..(8.0 + 6.0 * m.cell_w) as u32).any(|x| (6..(6.0 + m.cell_h) as u32).any(|y| before.pixel(x, y) != after.pixel(x, y)));
    assert!(changed, "no underline drawn");
    // Ctrl+click asks the app to open it
    vt.pointer_down(&ui, MouseButton::Left, x, y, CTRL);
    assert_eq!(vt.take_requests(), [Request::OpenUrl("https://example.com/".into())]);
    assert!(vt.selection.is_none());
    // a URL in the text is a link only with Ctrl; the final '.' is not part of it
    let (x, y) = at(&vt, 15.0, 0.0);
    vt.pointer_move(&ui, x, y, NONE);
    assert!(vt.hover().is_none());
    vt.update_hover(&ui, CTRL);
    assert_eq!(vt.hover().map(|h| h.url.as_str()), Some("http://plain.example/x"));
    // links can be turned off
    vt.set_settings(Settings { open_links: false, ..Settings::default() });
    vt.pointer_down(&ui, MouseButton::Left, x, y, CTRL);
    assert!(vt.take_requests().is_empty());
}

#[test]
fn kitty_keyboard_through_vterm() {
    let (_ui, mut vt) = setup();
    // legacy by default
    assert_eq!(vt.key(Key::Char('i'), CTRL), KeyResult::Send(vec![9]));
    vt.feed(b"\x1b[>1u");
    assert_eq!(vt.key(Key::Char('i'), CTRL), KeyResult::Send(b"\x1b[105;5u".to_vec()));
    assert_eq!(vt.key(Key::Tab, NONE), KeyResult::Send(b"\t".to_vec()));
    assert_eq!(vt.key_event(Key::Char('i'), CTRL, KeyAction::Release), KeyResult::Nothing);
    // all keys as escape codes: the text that follows the key is not sent twice
    vt.feed(b"\x1b[>11u");
    assert_eq!(vt.key(Key::Char('a'), NONE), KeyResult::Send(b"\x1b[97u".to_vec()));
    assert!(vt.text("a").is_empty());
    assert_eq!(vt.key_event(Key::Char('a'), NONE, KeyAction::Release), KeyResult::Send(b"\x1b[97;1:3u".to_vec()));
    // input method text (no key before it) is sent
    assert_eq!(vt.text("日本"), "日本".as_bytes());
    vt.feed(b"\x1b[<u\x1b[<u");
    assert_eq!(vt.key(Key::Escape, NONE), KeyResult::Send(vec![0x1b]));
}

#[test]
fn ime_preedit_at_the_cursor() {
    let (mut ui, mut vt) = setup();
    vt.feed(b"$ ");
    vt.set_preedit("にほん");
    vt.sync(&mut ui);
    assert_eq!(vt.view.preedit_shown(), Some(("にほん", (2, 0))));
    // the candidate window goes to the cursor cell
    let r = ui.ime_area().expect("ime area");
    let (cx, cy, cw, ch) = vt.view.cell_rect(&ui, 2, 0).unwrap();
    assert_eq!((r.x, r.y, r.width, r.height), (cx, cy, cw, ch));
    // the box is drawn over the cells
    ui.update(W, H);
    let s = ui.render(W as u32, H as u32, 1.0);
    let fg = vt.view.palette().unwrap().fg;
    let m = vt.view.metrics().unwrap();
    let underline = (6.0 + m.cell_h - 2.0) as u32;
    let near = |p: u32| (0..3).all(|i| ((p >> (i * 8)) & 0xFF).abs_diff((fg >> (i * 8)) & 0xFF) < 60);
    assert!((cx as u32..(cx + 6.0 * cw) as u32).any(|x| (underline - 3..underline + 2).any(|y| near(s.pixel(x, y)))));
    vt.set_preedit("");
    vt.sync(&mut ui);
    assert_eq!(vt.view.preedit_shown(), None);
}

#[test]
fn styled_underlines_are_drawn_in_their_color() {
    let (mut ui, mut vt) = setup();
    vt.feed(b"\x1b[4:3;58:2::255:0:0mcurly\x1b[0m \x1b[4:2mdouble\x1b[0m \x1b[4:4;58;5;10mdotted\x1b[0m \x1b[4:5mdashed");
    vt.sync(&mut ui);
    let s = ui.render(W as u32, H as u32, 1.0);
    let m = vt.view.metrics().unwrap();
    let red = |p: u32| ((p >> 16) & 0xFF) > ((p >> 8) & 0xFF) + 40 && ((p >> 16) & 0xFF) > (p & 0xFF) + 40;
    let lower_half = ((6.0 + m.cell_h * 0.6) as u32)..((6.0 + m.cell_h) as u32);
    let reds = (8..(8.0 + 5.0 * m.cell_w) as u32).filter(|&x| lower_half.clone().any(|y| red(s.pixel(x, y)))).count();
    assert!(reds > (4.0 * m.cell_w) as usize, "curly underline in red: {reds} columns");
}

#[test]
fn synchronized_output_holds_the_picture() {
    let (mut ui, mut vt) = setup();
    vt.set_settings(Settings { sync_timeout: Duration::from_secs(60), ..Settings::default() });
    vt.feed(b"\x1b[?2026hhalf a frame");
    let st = vt.sync(&mut ui);
    assert!(st.held && st.rows_changed == 0);
    assert!(vt.wake_at().is_some());
    vt.feed(b" done\x1b[?2026l");
    let st = vt.sync(&mut ui);
    assert!(!st.held && st.rows_changed == 1);
    // a program that never ends the frame is shown after the timeout
    vt.set_settings(Settings { sync_timeout: Duration::ZERO, ..Settings::default() });
    vt.feed(b"\x1b[?2026hmore");
    assert_eq!(vt.sync(&mut ui).rows_changed, 1);
}

#[test]
fn resize_reflows_the_text() {
    let (mut ui, mut vt) = setup();
    let (cols, _) = vt.size();
    let long: String = (0..cols + 10).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    vt.feed(format!("{long}\r\n$ ").as_bytes());
    assert_eq!(vt.term.screen.line(1).text(0, cols, true), long[cols..]);
    let m = vt.view.metrics().unwrap();
    vt.resize(&mut ui, W + 20.0 * m.cell_w, H).expect("wider");
    let (cols2, _) = vt.size();
    assert_eq!(vt.term.screen.line(0).text(0, cols2, true), long);
    assert_eq!(vt.term.screen.cursor(), (2, 1));
}

#[test]
fn unicode_placeholders_show_the_image() {
    let (mut ui, mut vt) = setup();
    let rgba = [200u8; 16 * 16 * 4];
    let b64 = rf_term::graphics::base64::encode(&rgba);
    vt.feed(format!("\x1b_Ga=T,U=1,f=32,s=16,v=16,i=7,c=2,r=1,q=2;{b64}\x1b\\").as_bytes());
    let ph = rf_term::PLACEHOLDER;
    vt.feed(format!("\x1b[38;5;7m{ph}\u{305}\u{305}{ph}\x1b[39m").as_bytes());
    vt.finish_images(&mut ui, W, H);
    assert_eq!(vt.view.images.shown(), 1);
}
