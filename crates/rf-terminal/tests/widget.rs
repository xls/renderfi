//! The `terminal` element in both modes, without a window: the bytes the
//! app writes in, the screen, and the actions that come out (input bytes
//! for keys with and without the kitty keyboard protocol, a bracketed
//! paste, the size, answers to the program, the title, the bell, links
//! and the clipboard). The process mode runs `sh` on a pty (Linux and
//! macOS); every shell a test starts ends by itself and is reaped.

use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Ui};
use rf_terminal::{Find, Mode, actions};

const W: f32 = 700.0;
const H: f32 = 420.0;

/// A UI with a toolbar and a terminal (`#t`) of 640 x 360 pixels.
fn setup(attrs: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    rf_terminal::install(&mut ui).unwrap();
    let markup = format!(r#"<box style="flex-direction: column"><text>A toolbar</text><terminal id="t" {attrs} style="width: 640px; height: 360px"/></box>"#);
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let t = ui.find("t").unwrap();
    (ui, t)
}

/// One frame: the update and the actions it made.
fn frame(ui: &mut Ui) -> Vec<Action> {
    ui.update(W, H);
    ui.take_actions()
}

/// The payloads of the actions named `name`.
fn sent(actions: &[Action], name: &str) -> Vec<String> {
    actions.iter().filter(|a| &*a.name == name && a.event == "emit").map(|a| a.payload.as_str().unwrap_or_default().to_string()).collect()
}

/// All the input bytes the actions carry, joined.
fn input(actions: &[Action]) -> String {
    sent(actions, actions::INPUT).concat()
}

fn key(ui: &mut Ui, k: Key, mods: Modifiers) -> Vec<Action> {
    let mut a = ui.input(Input::Key { key: k.clone(), pressed: true, mods });
    a.extend(ui.input(Input::Key { key: k, pressed: false, mods }));
    a
}

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };

#[test]
fn app_mode_shows_written_bytes_and_tells_its_size() {
    let (mut ui, t) = setup("");
    let started = frame(&mut ui);
    let info = rf_terminal::info(&mut ui, t).unwrap();
    assert_eq!(info.mode, Mode::App);
    assert!(info.cols > 60 && info.rows > 15, "{info:?}");
    // the size comes once at the start, for the other side (SSH: window-change)
    let size = sent(&started, actions::RESIZE);
    assert_eq!(size, [format!("{} {} {} {}", info.cols, info.rows, info.width_px, info.height_px)]);
    assert!(rf_terminal::write(&mut ui, t, b"hello \x1b[31mred\x1b[0m\r\nsecond line"));
    frame(&mut ui);
    let text = rf_terminal::text(&mut ui, t).unwrap();
    assert!(text.starts_with("hello red\nsecond line"), "{text:?}");
    // the toolbar is still there next to it
    assert!(ui.dump_tree().contains("A toolbar"));
    let toolbar = ui.context().node(t).unwrap().parent.unwrap();
    assert!(!rf_terminal::write(&mut ui, toolbar, b"x"), "a box is not a terminal");
}

#[test]
fn keys_text_and_the_kitty_protocol_come_out_as_input() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    ui.focus(Some(t));
    frame(&mut ui);
    // typed text, Enter, an arrow and Ctrl+C in the legacy encoding
    let mut a = key(&mut ui, Key::Char('l'), NONE);
    a.extend(ui.input(Input::Text("ls".into())));
    a.extend(key(&mut ui, Key::Enter, NONE));
    a.extend(key(&mut ui, Key::Up, NONE));
    a.extend(key(&mut ui, Key::Char('c'), CTRL));
    assert_eq!(input(&a), "ls\r\x1b[A\x03");
    // the program asks for the kitty keyboard protocol (disambiguate):
    // Escape and Ctrl+C become CSI u codes
    rf_terminal::write(&mut ui, t, b"\x1b[>1u");
    frame(&mut ui);
    let mut a = key(&mut ui, Key::Escape, NONE);
    a.extend(key(&mut ui, Key::Char('c'), CTRL));
    assert_eq!(input(&a), "\x1b[27u\x1b[99;5u");
    // with "report event types" a held key repeats and the release is sent
    rf_terminal::write(&mut ui, t, b"\x1b[>3u");
    frame(&mut ui);
    let mut a = ui.input(Input::Key { key: Key::Up, pressed: true, mods: NONE });
    a.extend(ui.input(Input::Key { key: Key::Up, pressed: true, mods: NONE }));
    a.extend(ui.input(Input::Key { key: Key::Up, pressed: false, mods: NONE }));
    // (a plain press keeps its short form; repeats and releases say what they are)
    assert_eq!(input(&a), "\x1b[A\x1b[1;1:2A\x1b[1;1:3A");
}

#[test]
fn tab_is_the_programs_and_ctrl_tab_leaves() {
    let mut ui = Ui::with_threads(1);
    rf_terminal::install(&mut ui).unwrap();
    let root = ui.load_markup(r#"<box><box id="b" focusable="true" style="width: 40px; height: 20px"/><terminal id="t" style="width: 300px; height: 160px"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let t = ui.find("t").unwrap();
    frame(&mut ui);
    ui.focus(Some(t));
    let a = key(&mut ui, Key::Tab, NONE);
    assert_eq!(input(&a), "\t");
    assert_eq!(ui.focused(), Some(t));
    key(&mut ui, Key::Tab, CTRL);
    assert_ne!(ui.focused(), Some(t), "Ctrl+Tab moves the focus on");
}

#[test]
fn a_paste_is_bracketed_when_the_program_asks() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    ui.focus(Some(t));
    let a = ui.paste(Some("one\ntwo"), None);
    assert_eq!(input(&a), "one\rtwo");
    rf_terminal::write(&mut ui, t, b"\x1b[?2004h");
    frame(&mut ui);
    let a = ui.paste(Some("one\ntwo"), None);
    assert_eq!(input(&a), "\x1b[200~one\rtwo\x1b[201~");
}

#[test]
fn answers_to_the_program_title_and_bell_are_actions() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    // a cursor position report and the device attributes
    rf_terminal::write(&mut ui, t, b"abc\x1b[6n\x1b[c\x1b]0;my title\x07\x07");
    let a = frame(&mut ui);
    let answer = input(&a);
    assert!(answer.starts_with("\x1b[1;4R\x1b[?"), "{answer:?}");
    assert_eq!(sent(&a, actions::TITLE), ["my title"]);
    assert_eq!(a.iter().filter(|a| &*a.name == actions::BELL).count(), 1);
    assert_eq!(rf_terminal::info(&mut ui, t).unwrap().title, "my title");
}

#[test]
fn a_new_size_is_reflowed_and_sent() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    let before = rf_terminal::info(&mut ui, t).unwrap();
    ui.set_style(t, "width: 320px; height: 200px").unwrap();
    let a = frame(&mut ui);
    let after = rf_terminal::info(&mut ui, t).unwrap();
    assert!(after.cols < before.cols && after.rows < before.rows, "{before:?} {after:?}");
    assert_eq!(sent(&a, actions::RESIZE), [format!("{} {} {} {}", after.cols, after.rows, after.width_px, after.height_px)]);
    // nothing more while the size stays
    assert!(sent(&frame(&mut ui), actions::RESIZE).is_empty());
}

#[test]
fn osc52_and_links_are_requests_the_app_approves() {
    let (mut ui, t) = setup(r#"clipboard-read="true""#);
    frame(&mut ui);
    // "aGVsbG8=" is "hello"
    rf_terminal::write(&mut ui, t, b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07");
    let a = frame(&mut ui);
    assert_eq!(sent(&a, actions::CLIPBOARD_WRITE), ["hello"]);
    assert_eq!(a.iter().filter(|a| &*a.name == actions::CLIPBOARD_READ).count(), 1);
    // the app answers: the program gets the text in base64
    rf_terminal::clipboard_reply(&mut ui, t, Some("hi"));
    let a = ui.take_actions();
    assert_eq!(input(&a), "\x1b]52;c;aGk=\x1b\\");
    // an OSC 8 link: Ctrl+click asks the app to open it
    rf_terminal::write(&mut ui, t, b"\r\n\x1b]8;;https://example.com/\x1b\\a link\x1b]8;;\x1b\\");
    frame(&mut ui);
    let m = rf_terminal::with_session(&mut ui, t, |s| s.view.metrics().unwrap()).unwrap();
    let r = ui.layout(t).unwrap().content;
    let (x, y) = (r.x + m.cell_w * 2.5, r.y + m.cell_h * 1.5);
    ui.input(Input::PointerMove { x, y });
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: CTRL });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    assert_eq!(sent(&a, actions::LINK), ["https://example.com/"]);
}

#[test]
fn reading_the_clipboard_is_off_by_default() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    rf_terminal::write(&mut ui, t, b"\x1b]52;c;?\x07");
    let a = frame(&mut ui);
    assert!(a.iter().all(|a| &*a.name != actions::CLIPBOARD_READ));
}

#[test]
fn a_drag_selects_and_find_scrolls_to_a_match() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    let mut out = String::new();
    for i in 0..200 {
        out += &format!("line {i}\r\n");
    }
    out += "the needle is here\r\n";
    for i in 200..260 {
        out += &format!("line {i}\r\n");
    }
    rf_terminal::write(&mut ui, t, out.as_bytes());
    frame(&mut ui);
    assert_eq!(rf_terminal::find(&mut ui, t, "NEEDLE", Find { backward: true, ..Find::default() }), Some(true));
    frame(&mut ui);
    let (selected, offset) = rf_terminal::with_session(&mut ui, t, |s| (s.selected_text(), s.term.screen.view_offset())).unwrap();
    assert_eq!(selected.as_deref(), Some("needle"));
    assert!(offset > 0, "the view scrolled back to the match");
    assert!(rf_terminal::text(&mut ui, t).unwrap().contains("the needle is here"));
    // case matters when asked; nothing is found then
    assert_eq!(rf_terminal::find(&mut ui, t, "NEEDLE", Find { backward: true, case_sensitive: true }), Some(false));
    // the scroll bar shows while the view is in the history
    assert!(ui.dump_tree().contains("term-thumb"));
}

#[test]
fn an_idle_terminal_does_no_work() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    rf_terminal::write(&mut ui, t, b"some output\r\n");
    for _ in 0..3 {
        frame(&mut ui);
        ui.render(W as u32, H as u32, 1.0);
    }
    // nothing arrived: the picture stays
    assert!(!ui.needs_render(W, H));
    assert!(!ui.needs_render(W, H));
}

#[test]
fn a_flood_of_output_is_shown_in_steps() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    let mut big = Vec::new();
    for i in 0..60_000 {
        big.extend_from_slice(format!("\x1b[3{}mline {i} of the big file\x1b[0m\r\n", i % 8).as_bytes());
    }
    big.extend_from_slice(b"the end");
    // the bytes come as a reader thread gives them: in pieces
    for piece in big.chunks(64 * 1024) {
        rf_terminal::write(&mut ui, t, piece);
    }
    let mut frames = 0;
    while !rf_terminal::text(&mut ui, t).unwrap().contains("the end") {
        let start = renderfi::time::Instant::now();
        frame(&mut ui);
        frames += 1;
        // one frame parses about 12 ms of output, then shows it
        assert!(start.elapsed().as_millis() < 500, "a frame took {:?}", start.elapsed());
        assert!(frames < 10_000);
    }
}

#[test]
fn two_terminals_and_one_goes() {
    let mut ui = Ui::with_threads(1);
    rf_terminal::install(&mut ui).unwrap();
    let root = ui.load_markup(r#"<box><terminal id="a" style="width: 300px; height: 200px"/><terminal id="b" style="width: 300px; height: 200px"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    rf_terminal::write(&mut ui, a, b"left");
    rf_terminal::write(&mut ui, b, b"right");
    frame(&mut ui);
    assert!(rf_terminal::text(&mut ui, a).unwrap().starts_with("left"));
    assert!(rf_terminal::text(&mut ui, b).unwrap().starts_with("right"));
    ui.destroy(a).unwrap();
    frame(&mut ui);
    rf_terminal::write(&mut ui, b, b" still here");
    frame(&mut ui);
    assert!(rf_terminal::text(&mut ui, b).unwrap().starts_with("right still here"));
    assert!(rf_terminal::info(&mut ui, a).is_none());
}

#[test]
fn css_variables_give_the_colors() {
    let (mut ui, t) = setup("");
    frame(&mut ui);
    ui.render(W as u32, H as u32, 1.0);
    // a theme that comes later: the terminal reads it again
    ui.set_stylesheet("theme", "terminal { --rf-term-bg: #102030; --rf-term-ansi-1: #ff0000; }").unwrap();
    for _ in 0..3 {
        frame(&mut ui);
        ui.render(W as u32, H as u32, 1.0);
    }
    let pal = rf_terminal::with_session(&mut ui, t, |s| s.view.palette().unwrap()).unwrap();
    assert_eq!((pal.bg & 0xFF_FFFF, pal.ansi[1] & 0xFF_FFFF), (0x10_2030, 0xFF_0000));
    let r = ui.layout(t).unwrap().rect;
    let s = ui.render(W as u32, H as u32, 1.0);
    assert_eq!(s.pixel((r.x + 2.0) as u32, (r.y + 2.0) as u32) & 0xFF_FFFF, 0x10_2030, "the terminal's background is the variable's");
}

#[cfg(unix)]
mod process {
    use super::*;

    /// Frames until `done` says so (a pty answers on its own thread).
    fn until(ui: &mut Ui, mut done: impl FnMut(&mut Ui, &[Action]) -> bool) -> Vec<Action> {
        let start = renderfi::time::Instant::now();
        let mut all = Vec::new();
        loop {
            all.extend(frame(ui));
            if done(ui, &all) {
                return all;
            }
            assert!(start.elapsed().as_secs() < 20, "timed out; actions: {:?}", all.iter().map(|a| a.name.to_string()).collect::<Vec<_>>());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_program_runs_on_a_pty_and_ends() {
        let (mut ui, t) = setup(r#"command="sh" args="-c 'echo hi from sh; stty size; exit 3'""#);
        let a = until(&mut ui, |_, a| a.iter().any(|a| &*a.name == actions::EXIT));
        let text = rf_terminal::text(&mut ui, t).unwrap();
        assert!(text.contains("hi from sh"), "{text:?}");
        // the program saw the terminal's size
        let info = rf_terminal::info(&mut ui, t).unwrap();
        assert!(text.contains(&format!("{} {}", info.rows, info.cols)), "{text:?} {info:?}");
        assert_eq!(a.iter().find(|a| &*a.name == actions::EXIT).unwrap().payload, renderfi::Value::Int(3 << 8));
        assert_eq!((info.mode, info.running), (Mode::Process, false));
        // no input actions in this mode: the bytes go to the pty
        assert!(sent(&a, actions::INPUT).is_empty());
    }

    #[test]
    fn typed_keys_reach_the_program() {
        let (mut ui, t) = setup(r#"command="sh" args="-c 'read line; echo got-$line'""#);
        until(&mut ui, |ui, _| rf_terminal::info(ui, t).is_some_and(|i| i.running));
        ui.focus(Some(t));
        ui.input(Input::Text("abc".into()));
        key(&mut ui, Key::Enter, NONE);
        until(&mut ui, |_, a| a.iter().any(|a| &*a.name == actions::EXIT));
        let text = rf_terminal::text(&mut ui, t).unwrap();
        assert!(text.contains("got-abc"), "{text:?}");
    }

    #[test]
    fn a_program_that_cannot_start_is_an_error() {
        let (mut ui, t) = setup(r#"command="/no/such/program""#);
        let a = until(&mut ui, |_, a| a.iter().any(|a| &*a.name == actions::ERROR || &*a.name == actions::EXIT));
        let errors = sent(&a, actions::ERROR);
        // either the start fails, or the child cannot run it and ends
        assert!(!errors.is_empty() || a.iter().any(|a| &*a.name == actions::EXIT), "{errors:?}");
        if let Some(e) = errors.first() {
            assert!(e.contains("/no/such/program"), "{e}");
            assert!(rf_terminal::text(&mut ui, t).unwrap().contains("cannot start"));
        }
    }

    #[test]
    fn a_terminal_that_goes_hangs_up_its_program() {
        let (mut ui, t) = setup(r#"command="sh" args="-c 'sleep 30'""#);
        until(&mut ui, |ui, _| rf_terminal::info(ui, t).is_some_and(|i| i.running));
        let pid = rf_terminal::info(&mut ui, t).unwrap().pid.unwrap();
        ui.destroy(t).unwrap();
        frame(&mut ui);
        // the shell gets SIGHUP and is reaped: its process is gone
        let start = renderfi::time::Instant::now();
        while std::path::Path::new(&format!("/proc/{pid}")).exists() && cfg!(target_os = "linux") {
            assert!(start.elapsed().as_secs() < 10, "the shell {pid} still runs");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[test]
fn the_terminal_keeps_the_rules_of_native_widgets() {
    use rf_testkit::{NativeCase, check_native_widgets};
    let make = || {
        let mut ui = Ui::with_threads(1);
        rf_terminal::install(&mut ui).unwrap();
        Box::new(ui)
    };
    use rf_testkit::Rule;
    let cases = [NativeCase::new("terminal")
        .markup(r#"<terminal id="w" style="width: 300px; height: 160px"/>"#)
        .skip(Rule::TabOut, "Tab is the program's key (completion in a shell), as in every terminal; Ctrl+Tab and Ctrl+Shift+Tab leave")];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
