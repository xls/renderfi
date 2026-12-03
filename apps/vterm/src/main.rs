//! vterm: your shell in a renderfi window.
//!
//!   cargo run --release -p vterm
//!   cargo run --release -p vterm -- --install-terminfo
//!
//! The window holds one `terminal` element of rf-terminal with
//! `command="$SHELL"`: the widget runs the shell on a pty, draws it and
//! takes the input. This file is the app around it: the window, the
//! clipboard, the user's settings and what the terminal asks of the app
//! (its title, links, the end of the shell).
//!
//! - Ctrl+Shift+C copies the selection, Ctrl+Shift+V pastes (on macOS
//!   also Cmd+C and Cmd+V).
//! - Ctrl+Shift+P shows and hides the profiler, over the terminal or in
//!   its own window (`RF_PROFILE=1` records from the start,
//!   `RF_PROFILE=window` opens it in its own window).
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
//! - Settings: `VTERM_FONT` (a family; default: the desktop's monospace
//!   font), `VTERM_FONT_SIZE` (points), `VTERM_TEXT_CONTRAST` (0..1),
//!   `VTERM_THEME`, `VTERM_WORD_CHARS`, `VTERM_OPEN_LINKS=0`,
//!   `VTERM_CLIPBOARD_READ=1` (programs may read the clipboard with OSC
//!   52; off by default), `VTERM_CLIPBOARD_WRITE=0`.
//! - `RF_RENDERER=cpu` uses the CPU renderer; `RF_AUTOCLOSE_MS=n` closes
//!   the window after n ms.

use renderfi::{NodeId, Ui, Value};
use rf_app::{AppWindow, Flow};
use rf_platform as pf;
use rf_term::keys::{Key, KeyAction, Mods};
use rf_terminal::actions;
use std::time::Duration;
use renderfi::time::Instant;

struct App {
    win: Option<AppWindow<Ui>>,
    term: NodeId,
    access: Option<rf_access::Bridge>,
    /// OSC 52 reads that wait for the clipboard.
    osc52_waiting: u32,
    auto_close: Option<Duration>,
    started: Instant,
}

/// The `terminal` node with the user's settings, as the UI's root.
fn terminal(ui: &mut Ui) -> NodeId {
    let s = vterm::settings_from_env();
    let term = ui.add(None, rf_terminal::TYPE, "flex-grow: 1").expect("terminal");
    let version = env!("CARGO_PKG_VERSION");
    let set = |ui: &mut Ui, name: &str, v: Value| ui.set(term, name, v).expect(name);
    set(ui, "command", "$SHELL".into());
    set(ui, "env", format!("TERM_PROGRAM=vterm TERM_PROGRAM_VERSION={version}").into());
    set(ui, "word-chars", s.word_chars.into());
    set(ui, "open-links", s.open_links.into());
    set(ui, "clipboard-read", s.clipboard.read.into());
    set(ui, "clipboard-write", s.clipboard.write.into());
    ui.set_root(term).expect("root");
    ui.focus(Some(term));
    term
}

/// The look: the user's font and size, and the colors of their own
/// terminal (ghostty's config) when there are some.
fn look(ui: &mut Ui) {
    // the desktop's monospace font (fc-match), or VTERM_FONT, as the UI's mono fonts
    let family = std::env::var("VTERM_FONT").ok().filter(|f| !f.trim().is_empty()).unwrap_or_else(|| "monospace".into());
    rf_terminal::fonts::use_family(ui, &family);
    // plain glyph coverage by default, as other terminals draw text
    ui.set_text_contrast(rf_util::env::number::<f32>("VTERM_TEXT_CONTRAST").unwrap_or(0.0));
    let mut css = String::new();
    if let Some(pt) = rf_util::env::number::<f32>("VTERM_FONT_SIZE").filter(|p| *p > 0.0) {
        css += &format!("terminal {{ --rf-term-font-size: {pt}; }}\n");
    } else {
        css += "terminal { --rf-term-font-size: 9; }\n";
    }
    if let Some(theme) = vterm::termtheme::import_css() {
        css += &theme;
    }
    if ui.set_stylesheet("vterm-user", &css).is_err() {
        eprintln!("vterm: the user's theme does not parse");
    }
}

impl App {
    /// What the terminal asks of the app.
    fn actions(&mut self, actions: Vec<renderfi::Action>) -> Flow {
        let Some(win) = &mut self.win else { return Flow::Exit };
        for a in actions.iter().filter(|a| a.node == self.term && a.event == "emit") {
            let text = a.payload.as_str().unwrap_or_default();
            match &*a.name {
                actions::TITLE => {
                    let title = if text.is_empty() { "vterm" } else { text };
                    win.window.set_title(title);
                    win.title = title.to_string();
                    if let Some(access) = &mut self.access {
                        access.set_window(title, win.focused);
                    }
                }
                actions::LINK => {
                    if let Err(e) = rf_terminal::links::open(text) {
                        eprintln!("cannot open {text}: {e}");
                    }
                }
                actions::CLIPBOARD_WRITE => win.window.set_clipboard(text),
                actions::PRIMARY_WRITE => win.window.set_clipboard_data(pf::Selection::Primary, pf::MimeData::from_text(text)),
                actions::CLIPBOARD_READ => {
                    // clipboard-read is on (VTERM_CLIPBOARD_READ=1): the user agreed
                    self.osc52_waiting += 1;
                    win.window.request_clipboard_data(pf::Selection::Clipboard, &[pf::mime::TEXT]);
                }
                actions::ERROR => {
                    eprintln!("vterm: {text}");
                    return Flow::Exit;
                }
                actions::EXIT => return Flow::Exit,
                _ => {}
            }
        }
        Flow::Continue
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let mut ui = Ui::new();
        // the terminal's stylesheet is in the binary; RF_ASSETS_DIR=crates/rf-terminal/src edits it live
        rf_app::use_assets(&mut ui, platform, renderfi::BundleAssets::new(rf_terminal::view::ASSETS));
        // emoji in colour and other scripts come from the fonts of the system (read when first needed)
        ui.enable_system_fonts();
        rf_terminal::install(&mut ui).expect("the terminal type");
        look(&mut ui);
        self.term = terminal(&mut ui);
        // the developer tools: Ctrl+Shift+P shows the profiler, Ctrl+Shift+I
        // the inspector, and `rf-inspect` can look into the terminal (a
        // release build only when started with --inspect)
        let inspect = std::env::args().any(|a| a == "--inspect");
        let protocol = if inspect { rf_app::tools::Protocol::LocalOnlyInRelease } else { rf_app::tools::Protocol::LocalOnly };
        rf_app::tools::install_with(&mut ui, rf_app::tools::Tools { protocol, ..Default::default() });
        rf_app::tools::set_app_name(&mut ui, "vterm");
        let desc = pf::WindowDesc { title: "vterm".into(), width: 900, height: 560, app_id: "renderfi.vterm".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut win = AppWindow::open(platform, &desc, ui, None)?;
        // typed text goes to the shell, so input methods (CJK) are always on
        win.window.set_ime_allowed(true);
        println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
        // screen readers (Orca): off until one runs; they read the rows as text
        self.access = Some(rf_app::accessibility(platform, &desc.title));
        self.win = Some(win);
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.win else { return Flow::Exit };
        match &event {
            pf::Event::CloseRequested { .. } => return Flow::Exit,
            // the window's focus is the terminal's: a hollow cursor, focus reports
            pf::Event::Focused { focused, .. } => {
                win.ui.focus(focused.then_some(self.term));
                if let Some(access) = &mut self.access {
                    access.set_window(&win.title, *focused);
                }
            }
            // an OSC 52 read: the clipboard's answer goes to the program
            pf::Event::ClipboardData { selection: pf::Selection::Clipboard, data, .. } if self.osc52_waiting > 0 => {
                self.osc52_waiting -= 1;
                let text = data.as_ref().and_then(|d| d.text());
                rf_terminal::clipboard_reply(&mut win.ui, self.term, text.as_deref());
                return Flow::Continue;
            }
            // keys with all the kitty protocol reports (modifier keys,
            // repeats, releases) go to the terminal; Command (macOS) keys
            // are the UI's edit keys (copy, paste)
            pf::Event::Key { key, pressed, repeat, mods, .. } if !mods.logo && win.ui.focused() == Some(self.term) => {
                if win.clock.event(win.id(), &event) {
                    return Flow::Continue; // a key of the developer tools
                }
                if let Some(k) = map_key(key) {
                    let action = match (pressed, repeat) {
                        (false, _) => KeyAction::Release,
                        (true, true) => KeyAction::Repeat,
                        (true, false) => KeyAction::Press,
                    };
                    let m = Mods { shift: mods.shift, ctrl: mods.ctrl, alt: mods.alt, logo: mods.logo };
                    rf_terminal::key(&mut win.ui, self.term, k, m, action);
                    win.clipboard.serve(&mut win.window, &mut win.ui);
                }
                return Flow::Continue;
            }
            _ => {}
        }
        let actions = win.event(&event);
        self.actions(actions)
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        if self.auto_close.is_some_and(|d| self.started.elapsed() >= d) {
            return Flow::Exit;
        }
        let Some(win) = &mut self.win else { return Flow::Exit };
        let drew = win.draw();
        // the screen as text for screen readers (nothing while none runs)
        if let Some(access) = &mut self.access {
            let on = access.is_active();
            rf_terminal::update_access(&mut win.ui, self.term, on);
            let asked = win.access_actions(access);
            drop(asked); // the terminal has no actions of its own for screen readers
            win.update_access(access, drew);
        }
        // what the terminal sent during the update (its title, the end of the shell)
        let actions = win.ui.take_actions();
        self.actions(actions)
    }

    fn timeout(&self) -> Option<Duration> {
        let t = self.win.as_ref()?.timeout();
        match self.auto_close {
            Some(_) => Some(t.unwrap_or(Duration::from_millis(50)).min(Duration::from_millis(50))),
            None => t,
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--install-terminfo") {
        install_terminfo();
        return;
    }
    let app = App { win: None, term: NodeId(0), access: None, osc52_waiting: 0, auto_close: rf_app::auto_close(), started: Instant::now() };
    if let Err(e) = rf_app::run(app) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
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

/// A key of the platform as an rf-term key, with the modifier keys (the
/// kitty protocol reports them).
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
