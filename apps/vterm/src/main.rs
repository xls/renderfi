//! vterm: your shell in a renderfi window.
//!
//!   cargo run --release -p vterm
//!
//! - Ctrl+Shift+C copies the selection, Ctrl+Shift+V pastes.
//! - Drag with the left button to select (hold Shift when the program
//!   uses the mouse). The selection is also the primary selection: the
//!   middle button pastes it (here and in other apps). The wheel and
//!   Shift+PageUp/PageDown scroll the history.
//! - Drop files from a file manager to type their paths (quoted), or drop
//!   text to type it.
//! - `RF_RENDERER=cpu` uses the CPU renderer; `RF_AUTOCLOSE_MS=n` closes
//!   the window after n ms; `RF_VERBOSE=1` prints frame times.
//!
//! The pty is read on a thread; its output comes to this (the UI) thread
//! through a channel, and the thread wakes the event loop with
//! `rf_platform::Waker`.

use renderfi::Ui;
use rf_app::Renderer;
use rf_platform as pf;
use rf_term::keys::{Key, Mods, MouseButton};
use rf_term::pty::{Command, Pty, Size};
use std::io::Read;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use vterm::{KeyResult, Vterm};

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
    // committed text arrives as Event::Text (the pre-edit is not shown yet)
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
    let (cols, rows) = vt.size();
    let pty = match Pty::spawn(&Command::shell(), pty_size(&vt)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot start the shell: {e}");
            std::process::exit(1);
        }
    };
    if verbose {
        println!("{cols}x{rows} cells, shell pid {}", pty.pid());
    }

    // the reader thread
    let (tx, rx) = mpsc::channel();
    let waker = platform.waker();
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

    let send = |bytes: &[u8]| {
        if !bytes.is_empty() {
            let _ = pty.write(bytes);
        }
    };
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    let mut force = true;
    let mut blink_at = Instant::now() + BLINK;
    let mut blink_on = true;
    let mut pointer = (0.0f32, 0.0f32);
    let mut mods = Mods::default();
    // output was left in the channel for the next round
    let mut pending = false;

    'run: loop {
        let blinking = vt.term.screen.modes.cursor_blink;
        let timeout = if pending { Some(Duration::ZERO) } else { [blinking.then(|| blink_at.saturating_duration_since(Instant::now())), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min() };
        for event in platform.wait_events(timeout) {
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
                pf::Event::Key { key, pressed, mods: m, .. } => {
                    mods = map_mods(m);
                    if !pressed {
                        continue;
                    }
                    let Some(k) = map_key(&key) else { continue };
                    match vt.key(k, mods) {
                        KeyResult::Send(bytes) => send(&bytes),
                        KeyResult::Copy(text) => window.set_clipboard(&text),
                        KeyResult::Paste => window.request_clipboard(),
                        KeyResult::Nothing => {}
                    }
                }
                pf::Event::Text { text, .. } => send(&vt.text(&text)),
                pf::Event::Clipboard { text: Some(text), .. } => send(&vt.paste(&text)),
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
        if auto_close.is_some_and(|d| started.elapsed() >= d) {
            break;
        }
        if let Some(title) = vt.term.screen.take_title() {
            let title = if title.is_empty() { "vterm".to_string() } else { title.to_string() };
            window.set_title(&title);
        }
        if blinking && Instant::now() >= blink_at {
            blink_on = !blink_on;
            blink_at = Instant::now() + BLINK;
        }
        vt.view.set_blink(blink_on || !blinking);

        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let (lw, lh) = (pw as f32 / scale, ph as f32 / scale);
        if vt.resize(&mut ui, lw, lh).is_some() {
            let _ = pty.resize(pty_size(&vt));
        }
        let t_sync = Instant::now();
        let synced = vt.sync(&mut ui);
        let sync_us = t_sync.elapsed().as_micros();
        if !ui.needs_render(lw, lh) && !force {
            continue;
        }
        let layout = ui.stats();
        force = false;
        let t = Instant::now();
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        // the input method's candidate list goes next to the cursor
        if let Some((x, y)) = vt.term.screen.view_cursor()
            && let Some((cx, cy, cw, ch)) = vt.view.cell_rect(&ui, x, y)
        {
            window.set_ime_cursor_area(cx, cy, cw, ch);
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

fn pty_size(vt: &Vterm) -> Size {
    let (cols, rows) = vt.size();
    let m = vt.view.metrics().unwrap_or(vterm::Metrics { cell_w: 8.0, cell_h: 16.0, font_size: 13.0 });
    Size { cols: cols as u16, rows: rows as u16, width_px: (cols as f32 * m.cell_w) as u16, height_px: (rows as f32 * m.cell_h) as u16 }
}

fn map_mods(m: pf::Modifiers) -> Mods {
    Mods { shift: m.shift, ctrl: m.ctrl, alt: m.alt }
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
        _ => return None,
    })
}
