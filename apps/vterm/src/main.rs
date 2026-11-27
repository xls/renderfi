//! vterm: your shell in a renderfi window.
//!
//!   cargo run --release -p vterm
//!   cargo run --release -p vterm -- --install-terminfo
//!
//! - Ctrl+Shift+C copies the selection, Ctrl+Shift+V pastes (on macOS
//!   also Cmd+C and Cmd+V).
//! - Ctrl+Shift+P shows and hides the profiler, over the terminal or in
//!   its own window (its Detach and Attach buttons move it; `RF_PROFILE=1`
//!   records from the start, `RF_PROFILE=window` opens it in its own
//!   window).
//! - Drag with the left button to select; double click selects a word,
//!   triple click a line, Alt+drag a rectangle, Shift+click extends. Hold
//!   Shift when the program uses the mouse. The selection is also the
//!   primary selection: the middle button pastes it (here and in other
//!   apps). The wheel and Shift+PageUp/PageDown scroll the history.
//! - Ctrl+click opens a link (OSC 8, or a URL in the text).
//! - Drop files from a file manager to type their paths (quoted), or drop
//!   text to type it.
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
use std::io::Read;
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
    // screen readers (Orca): off until one runs; they read the rows as text
    let mut access = rf_app::accessibility(&platform, &desc.title);
    let mut title = desc.title.clone();
    let mut window_focused = true;

    let mut ui = Ui::new();
    // theme.css is in the binary; RF_ASSETS_DIR=apps/vterm edits it live
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(vterm::view::ASSETS));
    // emoji in colour and other scripts come from the fonts of the system
    // (read when first needed)
    ui.enable_system_fonts();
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
    // input for the program goes through a writer thread, in order
    let writer = pty.writer().expect("pty writer");
    let send = |bytes: &[u8]| {
        writer.send(bytes);
    };
    // the developer tools: Ctrl+Shift+P shows the profiler; in debug mode
    // (RF_MODE=debug) Ctrl+Shift+C picks an element for the inspector and
    // `rf-inspect` can look into the terminal
    let mut tools = rf_app::ToolHost::new(&mut ui).expect("tools");
    // a release build can be inspected only when started with --inspect
    tools.allow_inspection(std::env::args().any(|a| a == "--inspect"));
    tools.set_app_name("vterm");
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    // the render thread and the present mode, as the environment asks
    renderer = renderer.with_options(&platform, ui.render_threads(), &rf_app::AppOptions::default());
    // frames follow the display; the program's output between two frames
    // is fed at once and shown in one frame
    let mut clock = rf_app::FrameClock::new();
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
            [clock.timeout(), blinking.then(|| blink_at.saturating_duration_since(now)), auto_close.map(|_| Duration::from_millis(50)), vt.wake_at().map(|t| t.saturating_duration_since(now)), tools.timeout(&ui)]
                .into_iter()
                .flatten()
                .min()
        };
        // (input sent by tools such as rf-inspect comes with the events)
        for event in tools.events(&window, platform.wait_events(timeout)) {
            if clock.event(window.id(), &event) {
                continue; // the display's frame events
            }
            if tools.event(&mut ui, &event) {
                // (a tool's own window never makes the terminal draw)
                force |= event.window() == window.id();
                continue;
            }
            // any input shows the cursor again
            let input = matches!(event, pf::Event::Key { pressed: true, .. } | pf::Event::Text { .. });
            match event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                pf::Event::Focused { focused, .. } => {
                    window_focused = focused;
                    access.set_window(&title, focused);
                    send(vt.set_focused(focused));
                }
                pf::Event::PointerMoved { x, y, .. } => {
                    pointer = (x, y);
                    send(&vt.pointer_move(&ui, x, y, mods));
                }
                pf::Event::PointerLeft { .. } => vt.pointer_left(),
                pf::Event::PointerButton { x, y, button, pressed, mods: m, .. } => {
                    mods = map_mods(m);
                    let Some(b) = map_button(button) else { continue };
                    if pressed && b == MouseButton::Middle && !vt.reporting(mods) {
                        // middle click: paste the primary selection
                        window.request_clipboard_data(pf::Selection::Primary, &[pf::mime::TEXT]);
                        continue;
                    }
                    let bytes = if pressed { vt.pointer_down(&ui, b, x, y, mods) } else { vt.pointer_up(&ui, b, x, y, mods) };
                    send(&bytes);
                    if !pressed
                        && b == MouseButton::Left
                        && let Some(text) = vt.selected_text()
                    {
                        // a new selection is the primary selection
                        window.set_clipboard_data(pf::Selection::Primary, pf::MimeData::from_text(&text));
                    }
                }
                pf::Event::Wheel { dy, mods: m, .. } => send(&vt.wheel(&ui, dy, pointer.0, pointer.1, map_mods(m))),
                pf::Event::Key { key, pressed, repeat, mods: m, .. } => {
                    let new_mods = map_mods(m);
                    if new_mods.ctrl != mods.ctrl {
                        // URLs in the text are links while Ctrl is held
                        vt.update_hover(&ui, new_mods);
                    }
                    mods = new_mods;
                    // Command (macOS; Super elsewhere) is never for the
                    // shell: Cmd+C and Cmd+V are copy and paste, and
                    // Ctrl+C stays the interrupt key
                    if m.logo {
                        if !pressed {
                            continue;
                        }
                        match key {
                            pf::Key::Char('c') => {
                                if let Some(text) = vt.selected_text() {
                                    window.set_clipboard(&text);
                                }
                            }
                            pf::Key::Char('v') => window.request_clipboard(),
                            _ => {}
                        }
                        continue;
                    }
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
                pf::Event::ClipboardData { data: Some(item), .. } => send(&vt.paste(&item.text().unwrap_or_default())),
                e @ (pf::Event::DragEnter { .. } | pf::Event::DragMove { .. } | pf::Event::DragLeave { .. } | pf::Event::Drop { .. }) => {
                    let actions = rf_app::map_event(&e).map(|i| ui.input(i)).unwrap_or_default();
                    rf_app::answer_drag(&ui, &mut window, &e);
                    for a in actions.iter().filter(|a| a.event == "drop") {
                        let files = ui.drop_data().is_some_and(|(mime, _)| pf::same_mime(mime, pf::mime::URI_LIST));
                        let text = vterm::dropped::dropped_text(a.payload.as_str().unwrap_or_default(), files);
                        send(&vt.paste(&text));
                    }
                }
                _ => {}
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
                Request::SetClipboard { text, primary: false } => window.set_clipboard(&text),
                Request::SetClipboard { text, primary: true } => window.set_clipboard_data(pf::Selection::Primary, pf::MimeData::from_text(&text)),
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
        if let Some(t) = vt.term.screen.take_title() {
            title = if t.is_empty() { "vterm".to_string() } else { t.to_string() };
            window.set_title(&title);
            access.set_window(&title, window_focused);
        }
        // the terminal has no actions; a focus request needs nothing more
        access.actions(&mut ui);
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

        // (the profiler's own window draws by itself)
        force |= tools.frame(&mut platform, &renderer, &mut ui);
        // May the window draw now? While a frame is on its way to the
        // screen, the output is only fed (above); the display's next frame
        // event wakes the loop and one frame shows all of it.
        if !clock.begin(&mut window, &mut renderer, &mut ui) {
            continue;
        }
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
        vt.update_access(&mut ui, access.is_active()); // the screen as text for screen readers (nothing while none runs)
        let sync_us = t_sync.elapsed().as_micros();
        let drew = ui.needs_render(lw, lh) || force;
        rf_app::update_access(&mut access, &window, &ui, drew);
        if !drew {
            clock.end(&mut window, &mut renderer, &ui, false);
            continue;
        }
        let layout = ui.stats();
        force = false;
        let t = Instant::now();
        if let Err(e) = tools.draw(&mut renderer, &mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        clock.end(&mut window, &mut renderer, &ui, true);
        force |= renderer.take_skipped();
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
        pf::Key::Char(c) | pf::Key::Numpad(c) => Key::Char(*c),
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
