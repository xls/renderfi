//! vterm: your shell in a renderfi window.
//!
//!   cargo run --release -p vterm
//!   cargo run --release -p vterm -- --install-terminfo
//!
//! - Ctrl+Shift+C copies the selection, Ctrl+Shift+V pastes.
//! - Ctrl+Shift+P opens the profiler over the terminal (`RF_PROFILE=1`
//!   records from the start).
//! - Drag with the left button to select; double click selects a word,
//!   triple click a line, Alt+drag a rectangle, Shift+click extends. Hold
//!   Shift when the program uses the mouse. The wheel and
//!   Shift+PageUp/PageDown scroll the history.
//! - Ctrl+click opens a link (OSC 8, or a URL in the text).
//! - `--install-terminfo` installs the `rf-term` terminfo entry into
//!   `~/.terminfo`; the shell then gets `TERM=rf-term`.
//! - Settings: `RF_TERM_WORD_CHARS`, `RF_TERM_OPEN_LINKS=0`,
//!   `RF_TERM_CLIPBOARD_READ=1` (programs may read the clipboard with OSC
//!   52; off by default), `RF_TERM_CLIPBOARD_WRITE=0`.
//! - `RF_RENDERER=cpu` uses the CPU renderer; `RF_AUTOCLOSE_MS=n` closes
//!   the window after n ms; `RF_VERBOSE=1` prints frame times.
//!
//! The pty is read on one thread and written on another; output comes to
//! this (the UI) thread through a channel, and the reader wakes the event
//! loop with `rf_platform::Waker`. Writes never block the UI, so a big
//! paste does not freeze the window while the program reads it.

use renderfi::Ui;
use rf_app::Renderer;
use rf_platform as pf;
use rf_term::keys::{Key, KeyAction, Mods, MouseButton};
use rf_term::pty::{Command, Pty};
use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use vterm::{KeyResult, Request, Vterm};

/// What the reader thread sends.
enum Msg {
    Output(Vec<u8>),
    Exited,
}

const BLINK: Duration = Duration::from_millis(530);
/// Most time spent parsing output before a frame is shown: a flood of
/// output (`cat bigfile`) still shows frames and takes input.
const FEED_BUDGET: Duration = Duration::from_millis(12);

fn main() {
    if std::env::args().any(|a| a == "--install-terminfo") {
        install_terminfo();
        return;
    }
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let desc = pf::WindowDesc { title: "vterm".into(), width: 900, height: 560, app_id: "renderfi.vterm".into(), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("create window");
    // declared after the window, so it is dropped (and its surface freed) first
    let mut renderer = Renderer::new(&window);
    // typed text goes to the shell, so input methods (CJK) are always on;
    // the text being composed is shown at the cursor, commits come as Event::Text
    window.set_ime_allowed(true);
    let verbose = std::env::var("RF_VERBOSE").is_ok();
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());

    let mut ui = Ui::new();
    for f in vterm::add_fallback_fonts(&mut ui) {
        if verbose {
            println!("fallback font: {f}");
        }
    }
    let (w, h, _) = window.size();
    let mut vt = Vterm::new(&mut ui, w as f32, h as f32);
    vt.set_settings(vterm::Settings::from_env());
    // the user's own terminal colors (ghostty's config), so vterm matches it
    if let Some(css) = vterm::termtheme::import_css() {
        if ui.set_stylesheet("vterm-user-theme", &css).is_ok() {
            vt.read_theme(&mut ui);
        }
        if verbose {
            println!("terminal colors from the user's ghostty config");
        }
    }
    vt.set_scale(&mut ui, window.scale());
    let _ = vt.resize(&mut ui, w as f32, h as f32);
    let (cols, rows) = vt.size();
    let cmd = Command::shell("vterm", env!("CARGO_PKG_VERSION"));
    let pty = match Pty::spawn(&cmd, vt.pty_size()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot start the shell: {e}");
            std::process::exit(1);
        }
    };
    if verbose {
        println!("{cols}x{rows} cells, shell pid {}, TERM={}", pty.pid(), rf_term::terminfo::term());
    }

    // the reader thread
    let (tx, rx) = mpsc::channel();
    let waker = platform.waker();
    // a decoded image wakes the loop, so it shows at once
    let image_waker = platform.waker();
    ui.set_image_loaded_callback(move || image_waker.wake());
    let mut reader = pty.reader().expect("pty reader");
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(n) if n > 0 => {
                    if tx.send(Msg::Output(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
                _ => {
                    let _ = tx.send(Msg::Exited);
                    waker.wake();
                    return;
                }
            }
            waker.wake();
        }
    });
    // the writer thread: input for the program, in order
    let (wtx, wrx) = mpsc::channel::<Vec<u8>>();
    let mut writer = pty.writer().expect("pty writer");
    std::thread::spawn(move || {
        for bytes in wrx {
            if writer.write_all(&bytes).is_err() {
                return;
            }
        }
    });
    let send = |bytes: &[u8]| {
        if !bytes.is_empty() {
            let _ = wtx.send(bytes.to_vec());
        }
    };
    // the profiler: Ctrl+Shift+P opens it over the terminal
    let mut profiler = rf_profiler::Profiler::new(&mut ui).expect("profiler");
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    let mut force = true;
    let mut blink_at = Instant::now() + BLINK;
    let mut blink_on = true;
    let mut pointer = (0.0f32, 0.0f32);
    let mut mods = Mods::default();
    let mut cursor_icon = pf::CursorIcon::Text;
    // output was left in the channel for the next round
    let mut pending = false;

    'run: loop {
        let blinking = vt.term.screen.modes.cursor_blink;
        let now = Instant::now();
        let timeout = if pending {
            Some(Duration::ZERO)
        } else {
            [blinking.then(|| blink_at.saturating_duration_since(now)), auto_close.map(|_| Duration::from_millis(50)), vt.wake_at().map(|t| t.saturating_duration_since(now))].into_iter().flatten().min()
        };
        for event in platform.wait_events(timeout) {
            if rf_app::profiler_event(&mut profiler, &mut ui, &event) {
                force = true;
                continue;
            }
            // any input shows the cursor again
            let input = matches!(event, pf::Event::Key { pressed: true, .. } | pf::Event::Text { .. });
            match event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                pf::Event::Focused { focused, .. } => send(vt.set_focused(focused)),
                pf::Event::PointerMoved { x, y, .. } => {
                    pointer = (x, y);
                    send(&vt.pointer_move(&ui, x, y, mods));
                }
                pf::Event::PointerLeft { .. } => vt.pointer_left(),
                pf::Event::PointerButton { x, y, button, pressed, mods: m, .. } => {
                    mods = map_mods(m);
                    let Some(b) = map_button(button) else { continue };
                    let bytes = if pressed { vt.pointer_down(&ui, b, x, y, mods) } else { vt.pointer_up(&ui, b, x, y, mods) };
                    send(&bytes);
                }
                pf::Event::Wheel { dy, mods: m, .. } => send(&vt.wheel(&ui, dy, pointer.0, pointer.1, map_mods(m))),
                pf::Event::Key { key, pressed, repeat, mods: m, .. } => {
                    let new_mods = map_mods(m);
                    if new_mods.ctrl != mods.ctrl {
                        // URLs in the text are links while Ctrl is held
                        vt.update_hover(&ui, new_mods);
                    }
                    mods = new_mods;
                    let Some(k) = map_key(&key) else { continue };
                    let action = match (pressed, repeat) {
                        (false, _) => KeyAction::Release,
                        (true, true) => KeyAction::Repeat,
                        (true, false) => KeyAction::Press,
                    };
                    match vt.key_event(k, mods, action) {
                        KeyResult::Send(bytes) => send(&bytes),
                        KeyResult::Copy(text) => window.set_clipboard(&text),
                        KeyResult::Paste => window.request_clipboard(),
                        KeyResult::Nothing => {}
                    }
                }
                pf::Event::Text { text, .. } => send(&vt.text(&text)),
                pf::Event::ImePreedit { text, .. } => vt.set_preedit(&text),
                pf::Event::Clipboard { text, .. } => send(&vt.clipboard_text(text.as_deref())),
            }
            if input {
                blink_on = true;
                blink_at = Instant::now() + BLINK;
            }
        }
        // the program's output, all of it, then one frame
        let t_feed = Instant::now();
        let mut fed = 0;
        pending = false;
        loop {
            if t_feed.elapsed() >= FEED_BUDGET {
                // more may be queued: show a frame first, then go on
                pending = true;
                break;
            }
            match rx.try_recv() {
                Ok(Msg::Output(bytes)) => {
                    fed += bytes.len();
                    let answer = vt.feed(&bytes);
                    send(&answer);
                }
                Ok(Msg::Exited) => break 'run,
                Err(_) => break,
            }
        }
        let feed_us = t_feed.elapsed().as_micros();
        for r in vt.take_requests() {
            match r {
                Request::SetClipboard(text) => window.set_clipboard(&text),
                Request::ReadClipboard => window.request_clipboard(),
                Request::OpenUrl(url) => {
                    if let Err(e) = vterm::links::open(&url) {
                        eprintln!("cannot open {url}: {e}");
                    }
                }
            }
        }
        if auto_close.is_some_and(|d| started.elapsed() >= d) {
            break;
        }
        if let Some(title) = vt.term.screen.take_title() {
            let title = if title.is_empty() { "vterm".to_string() } else { title.to_string() };
            window.set_title(&title);
        }
        let icon = if vt.hover().is_some() { pf::CursorIcon::Pointer } else { pf::CursorIcon::Text };
        if icon != cursor_icon {
            cursor_icon = icon;
            window.set_cursor(icon);
        }
        if blinking && Instant::now() >= blink_at {
            blink_on = !blink_on;
            blink_at = Instant::now() + BLINK;
        }
        vt.view.set_blink(blink_on || !blinking);

        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let (lw, lh) = (pw as f32 / scale, ph as f32 / scale);
        let old_px = vt.pty_size();
        vt.set_scale(&mut ui, scale);
        if vt.resize(&mut ui, lw, lh).is_some() || vt.pty_size() != old_px {
            let _ = pty.resize(vt.pty_size());
        }
        let t_sync = Instant::now();
        let synced = vt.sync(&mut ui);
        let sync_us = t_sync.elapsed().as_micros();
        let profiler_changed = profiler.frame(&mut ui);
        if !ui.needs_render(lw, lh) && !profiler_changed && !force {
            continue;
        }
        let layout = ui.stats();
        force = false;
        let t = Instant::now();
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        // the input method's candidate list goes next to the cursor
        if let Some(r) = ui.ime_area() {
            window.set_ime_cursor_area(r.x, r.y, r.width, r.height);
        }
        if verbose {
            let st = ui.stats();
            let st = renderfi::FrameStats { display_list_micros: st.display_list_micros, ..layout };
            println!(
                "frame {pw}x{ph}: fed {fed} B in {feed_us} us, sync {} rows in {sync_us} us, layout {} us (relayout {}), display list {} us, draw {} us",
                synced.rows_changed,
                st.layout_micros,
                st.relayout,
                st.display_list_micros,
                t.elapsed().as_micros()
            );
        }
    }
}

/// `--install-terminfo`: compile the `rf-term` entry into `~/.terminfo`.
fn install_terminfo() {
    let Some(dir) = rf_term::terminfo::user_dir() else {
        eprintln!("HOME is not set");
        std::process::exit(1);
    };
    match rf_term::terminfo::install(&dir) {
        Ok(()) => println!("installed the {} terminfo entry into {}; new shells in vterm get TERM={}", rf_term::terminfo::NAME, dir.display(), rf_term::terminfo::NAME),
        Err(e) => {
            eprintln!("cannot install the terminfo entry: {e}");
            std::process::exit(1);
        }
    }
}

fn map_mods(m: pf::Modifiers) -> Mods {
    Mods { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo }
}

fn map_button(b: pf::MouseButton) -> Option<MouseButton> {
    Some(match b {
        pf::MouseButton::Left => MouseButton::Left,
        pf::MouseButton::Middle => MouseButton::Middle,
        pf::MouseButton::Right => MouseButton::Right,
        pf::MouseButton::Other(_) => return None,
    })
}

fn map_key(k: &pf::Key) -> Option<Key> {
    Some(match k {
        pf::Key::Char(c) => Key::Char(*c),
        pf::Key::Space => Key::Char(' '),
        pf::Key::Enter => Key::Enter,
        pf::Key::Tab => Key::Tab,
        pf::Key::Backspace => Key::Backspace,
        pf::Key::Escape => Key::Escape,
        pf::Key::Delete => Key::Delete,
        pf::Key::Insert => Key::Insert,
        pf::Key::Left => Key::Left,
        pf::Key::Right => Key::Right,
        pf::Key::Up => Key::Up,
        pf::Key::Down => Key::Down,
        pf::Key::Home => Key::Home,
        pf::Key::End => Key::End,
        pf::Key::PageUp => Key::PageUp,
        pf::Key::PageDown => Key::PageDown,
        pf::Key::F(n) => Key::F(*n),
        pf::Key::Shift => Key::Shift,
        pf::Key::Control => Key::Ctrl,
        pf::Key::Alt => Key::Alt,
        pf::Key::Logo => Key::Super,
        pf::Key::Unknown(_) => return None,
    })
}
