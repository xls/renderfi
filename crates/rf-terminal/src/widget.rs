//! The `terminal` element: a native widget and the hook that runs it.
//!
//! The widget gets the input (keys, text, the mouse, the focus, paste) the
//! way every native widget does, and the engine keeps its rules for it
//! (disabled, inert, Tab, the pointer capture). Its picture is normal
//! nodes inside it ([`crate::view`]), which only code with the whole `Ui`
//! can change. So a hook ([`TerminalHook`]) does that work:
//!
//! - before each update (`UiHook::before_update`) it parses the output
//!   that arrived and changes the rows that differ, so one layout shows
//!   them;
//! - after the update (`UiHook::updated`) it builds the view of a new
//!   terminal, follows a new size, and shows what the input changed.
//!
//! The hook does nothing while no terminal changed: a flag says when one
//! did. The pty's reader thread sets it and wakes the app's loop
//! (`Ui::wake_callback`).

use crate::dropped;
use crate::local::{self, Inbox, Local, Notify};
use crate::session::{KeyResult, Request, Session, Settings};
use crate::{Find, actions};
use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Rect, Selectable, VarsStamp, WidgetCx, prop};
use renderfi::{Action, Clip, EditCommand, EditKeys, Error, Input, Kind, Modifiers, NodeId, PointerButton, Ui, UiHook, Value};
use rf_term::keys::{Key, KeyAction, Mods, MouseButton};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

/// Most time spent parsing output before a frame is shown: a flood of
/// output still shows frames and takes input.
const BUDGET: Duration = Duration::from_millis(12);
/// The cursor's blink: on and off this long each.
const BLINK: f64 = 0.53;

/// How a terminal gets its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// No `command`: the app writes the bytes in ([`crate::write`]) and
    /// gets what the terminal sends as actions.
    App,
    /// `command` runs on a pseudo terminal.
    Process,
}

/// The state of a terminal ([`crate::info`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub mode: Mode,
    pub cols: u16,
    pub rows: u16,
    /// The size of the cells in device pixels.
    pub width_px: u16,
    pub height_px: u16,
    /// The program runs (process mode).
    pub running: bool,
    /// The program's exit status, once it ended.
    pub exit_code: Option<i32>,
    /// The program's process id (process mode, while it runs).
    pub pid: Option<i32>,
    /// The title the program set last.
    pub title: String,
}

/// What the terminals of one UI share with the hook.
#[derive(Default)]
struct Shared {
    /// A terminal has work for the hook.
    dirty: AtomicBool,
    /// The terminal nodes that are alive.
    terms: Mutex<Vec<NodeId>>,
    /// Images of terminals that went: the hook frees them.
    dead_images: Mutex<Vec<String>>,
}

impl Shared {
    fn mark(&self) {
        self.dirty.store(true, Ordering::Release);
    }
}

/// The attributes that start a program.
#[derive(Clone, Debug, Default, PartialEq)]
struct Config {
    command: String,
    args: String,
    cwd: String,
    env: String,
}

impl Config {
    fn read(cx: &WidgetCx) -> Config {
        Config { command: cx.prop_string("command").to_string(), args: cx.prop_string("args").to_string(), cwd: cx.prop_string("cwd").to_string(), env: cx.prop_string("env").to_string() }
    }

    fn mode(&self) -> Mode {
        if self.command.trim().is_empty() { Mode::App } else { Mode::Process }
    }
}

fn read_settings(cx: &WidgetCx) -> Settings {
    let mut s = Settings::default();
    let chars = cx.prop_string("word-chars");
    if !chars.is_empty() {
        s.word_chars = chars.to_string();
    }
    s.open_links = cx.prop_bool("open-links");
    s.clipboard.read = cx.prop_bool("clipboard-read");
    s.clipboard.write = cx.prop_bool("clipboard-write");
    s
}

/// A terminal's state. It is out of the widget while the hook works on it.
struct State {
    session: Option<Session>,
    local: Option<Local>,
    config: Config,
    settings: Settings,
    scrollback: usize,
    /// Start the program (again) once the size is known.
    restart: bool,
    title: String,
    /// The size last told to the program: cols, rows, pixels.
    sent_size: Option<rf_term::pty::Size>,
    /// Actions to send: (name, payload).
    emits: Vec<(&'static str, Value)>,
    /// Keys held, for repeats.
    held: Vec<renderfi::Key>,
    focused: bool,
    blink_on: bool,
    blink_next: f64,
    /// The device scale of the last callback.
    scale: f32,
    /// The root's content corner in the layout (local + this = layout).
    origin: (f32, f32),
    /// The scroll bar's track (local), while it shows.
    scrollbar: Option<(f32, f32, f32, f32)>,
    dragging_bar: bool,
    /// The input method's place (local).
    ime: Option<Rect>,
    /// More output waits: ask for another frame.
    backlog: bool,
    /// The program's output ended; its exit status is not known yet.
    reaping: bool,
    /// The CSS variables or the text style changed: read the theme again.
    theme_changed: bool,
}

impl State {
    fn mode(&self) -> Mode {
        self.config.mode()
    }

    /// Bytes for the program: to the pty, or out as an action.
    fn send(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        match self.mode() {
            Mode::Process => {
                if let Some(l) = &self.local {
                    l.send(bytes);
                }
            }
            // (only an old X10 mouse report past column 95 is not UTF-8:
            // programs today ask for SGR reports)
            Mode::App => {
                if let Ok(text) = std::str::from_utf8(bytes) {
                    self.emits.push((actions::INPUT, Value::from(text)));
                }
            }
        }
    }

    fn requests(&mut self) {
        let Some(s) = &mut self.session else { return };
        for r in s.take_requests() {
            self.emits.push(match r {
                Request::SetClipboard { text, primary: false } => (actions::CLIPBOARD_WRITE, Value::from(text)),
                Request::SetClipboard { text, primary: true } => (actions::PRIMARY_WRITE, Value::from(text)),
                Request::ReadClipboard => (actions::CLIPBOARD_READ, Value::Null),
                Request::OpenUrl(url) => (actions::LINK, Value::from(url)),
            });
        }
    }

    /// The input shows the cursor again.
    fn wake_cursor(&mut self, now: f64) {
        self.blink_on = true;
        self.blink_next = now + BLINK;
        if let Some(s) = &mut self.session {
            s.view.set_blink(true);
        }
    }

    /// The work after a callback or the hook: actions, timers, the input
    /// method's place.
    fn after(&mut self, cx: &mut WidgetCx) {
        for (name, payload) in self.emits.drain(..) {
            cx.emit(name, payload);
        }
        self.scale = cx.pixel_scale();
        if cx.is_focused()
            && let Some(r) = self.ime
        {
            cx.set_ime_area(r);
        }
        let now = cx.time();
        let mut due: Option<f64> = None;
        let mut at = |t: f64| due = Some(due.map_or(t, |d: f64| d.min(t)));
        if let Some(s) = &self.session {
            if s.term.screen.modes.cursor_blink && self.focused {
                if self.blink_next <= now {
                    self.blink_next = now + BLINK;
                }
                at(self.blink_next);
            }
            if let Some(w) = s.wake_at() {
                at(now + w.saturating_duration_since(Instant::now()).as_secs_f64());
            }
        }
        if self.reaping {
            at(now + 0.02);
        }
        if let Some(t) = due {
            cx.request_tick_at(t);
        }
        if self.backlog {
            cx.request_frame();
        }
    }

    fn mods(m: Modifiers) -> Mods {
        Mods { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo }
    }

    fn button(b: PointerButton) -> Option<MouseButton> {
        Some(match b {
            PointerButton::Primary => MouseButton::Left,
            PointerButton::Middle => MouseButton::Middle,
            PointerButton::Secondary => MouseButton::Right,
            _ => return None,
        })
    }

    /// A local position in the layout's coordinates (what the session takes).
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (x + self.origin.0, y + self.origin.1)
    }

    fn in_bar(&self, x: f32, y: f32) -> bool {
        self.scrollbar.is_some_and(|(bx, by, bw, bh)| x >= bx - 4.0 && x < bx + bw + 2.0 && y >= by && y < by + bh)
    }

    /// Scroll so that the thumb's middle is at `y` (local).
    fn drag_bar(&mut self, y: f32) {
        let (Some((_, by, _, bh)), Some(s)) = (self.scrollbar, &mut self.session) else { return };
        let screen = &mut s.term.screen;
        let history = screen.scrollback_len();
        let total = (history + screen.rows()) as f32;
        let frac = ((y - by) / bh.max(1.0)).clamp(0.0, 1.0);
        let first = (frac * total - screen.rows() as f32 / 2.0).clamp(0.0, history as f32) as usize;
        let offset = history - first;
        screen.scroll_view(offset as isize - screen.view_offset() as isize);
    }

    /// A key, as the platform gave it. True: used.
    fn key(&mut self, cx: &mut WidgetCx, key: Key, mods: Mods, action: KeyAction) -> bool {
        let Some(s) = &mut self.session else { return false };
        if key == Key::Tab && mods.ctrl {
            // Tab is the program's (completion); Ctrl+Tab and Ctrl+Shift+Tab leave the terminal
            return false;
        }
        if action != KeyAction::Release {
            // the terminal's own edit keys: Ctrl+Shift+C and V, Shift+Insert
            let edit = mods.ctrl && mods.shift && !mods.alt;
            match key {
                Key::Char('c' | 'C') if edit => {
                    if let Some(t) = s.selected_text() {
                        cx.copy_to_clipboard(t);
                    }
                    return true;
                }
                Key::Char('v' | 'V') if edit => {
                    cx.request_paste();
                    return true;
                }
                Key::Insert if mods.shift && !mods.ctrl && !mods.alt => {
                    cx.request_paste();
                    return true;
                }
                _ => {}
            }
        }
        let r = s.key_event(key, mods, action);
        let now = cx.time();
        let used = match r {
            KeyResult::Send(bytes) => {
                self.send(&bytes);
                true
            }
            KeyResult::Copy(t) => {
                cx.copy_to_clipboard(t);
                true
            }
            KeyResult::Paste => {
                cx.request_paste();
                true
            }
            KeyResult::Nothing => false,
        };
        if action != KeyAction::Release {
            self.wake_cursor(now);
        }
        used
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let reporting = |s: &Session, m: Mods| s.reporting(m);
        match event {
            Event::FocusIn | Event::FocusOut => {
                self.focused = matches!(event, Event::FocusIn);
                let now = cx.time();
                self.wake_cursor(now);
                if let Some(s) = &mut self.session {
                    let bytes = s.set_focused(self.focused);
                    self.send(bytes);
                }
                Handled::No
            }
            Event::Key { key, pressed, mods } => {
                let Some(k) = map_key(key) else { return Handled::No };
                let action = if !*pressed {
                    self.held.retain(|h| h != key);
                    KeyAction::Release
                } else if self.held.contains(key) {
                    KeyAction::Repeat
                } else {
                    self.held.push(key.clone());
                    KeyAction::Press
                };
                if self.key(cx, k, State::mods(*mods), action) { Handled::Yes } else { Handled::No }
            }
            Event::Text(text) => {
                let Some(s) = &mut self.session else { return Handled::No };
                let bytes = s.text(text);
                self.send(&bytes);
                let now = cx.time();
                self.wake_cursor(now);
                Handled::Yes
            }
            Event::ImePreedit(text) => {
                let Some(s) = &mut self.session else { return Handled::No };
                s.set_preedit(text);
                Handled::Yes
            }
            Event::PointerDown { x, y, button, mods } => {
                if *button == PointerButton::Primary && self.in_bar(*x, *y) {
                    self.dragging_bar = true;
                    self.drag_bar(*y);
                    return Handled::Yes;
                }
                let (Some(b), m) = (State::button(*button), State::mods(*mods)) else { return Handled::No };
                let (ax, ay) = self.at(*x, *y);
                let Some(s) = &mut self.session else { return Handled::No };
                if b == MouseButton::Middle && !reporting(s, m) {
                    cx.request_primary_paste();
                    return Handled::Yes;
                }
                let bytes = s.pointer_down(b, ax, ay, m);
                self.send(&bytes);
                self.requests();
                Handled::Yes
            }
            Event::PointerMove { x, y, mods, .. } => {
                if self.dragging_bar {
                    self.drag_bar(*y);
                    return Handled::Yes;
                }
                let (ax, ay) = self.at(*x, *y);
                let Some(s) = &mut self.session else { return Handled::No };
                let bytes = s.pointer_move(ax, ay, State::mods(*mods));
                self.send(&bytes);
                Handled::Yes
            }
            Event::PointerUp { x, y, button, mods } => {
                if std::mem::take(&mut self.dragging_bar) {
                    return Handled::Yes;
                }
                let (Some(b), m) = (State::button(*button), State::mods(*mods)) else { return Handled::No };
                let (ax, ay) = self.at(*x, *y);
                let Some(s) = &mut self.session else { return Handled::No };
                let bytes = s.pointer_up(b, ax, ay, m);
                let selected = b == MouseButton::Left && s.selection.is_some();
                self.send(&bytes);
                if selected {
                    // the new selection is the primary selection (X11, Wayland)
                    cx.selection_changed();
                }
                Handled::Yes
            }
            Event::PointerLeave => {
                if let Some(s) = &mut self.session {
                    s.pointer_left();
                }
                Handled::No
            }
            Event::Wheel { x, y, dy, mods, .. } => {
                let (ax, ay) = self.at(*x, *y);
                let Some(s) = &mut self.session else { return Handled::No };
                let bytes = s.wheel(*dy, ax, ay, State::mods(*mods));
                self.send(&bytes);
                Handled::Yes
            }
            Event::Frame { time } => {
                if *time >= self.blink_next && self.focused {
                    self.blink_on = !self.blink_on;
                    self.blink_next = time + BLINK;
                    if let Some(s) = &mut self.session {
                        let blinking = s.term.screen.modes.cursor_blink;
                        s.view.set_blink(self.blink_on || !blinking);
                    }
                }
                Handled::No
            }
            _ => Handled::No,
        }
    }

    /// The hook's work for this terminal. `after`: the layout is new (the
    /// hook runs after an update); else an update follows. True: the
    /// nodes changed after the layout, so lay out again.
    fn process(&mut self, ui: &mut Ui, node: NodeId, inbox: &Arc<Inbox>, shared: &Arc<Shared>, after: bool, dirty: bool) -> bool {
        let Some(s) = &mut self.session else {
            if !after || !ui.is_displayed(node) {
                // (a terminal that is not shown waits: it needs a layout for its size)
                return false;
            }
            let mut s = Session::attach(ui, node, self.scrollback);
            s.set_settings(self.settings.clone());
            s.set_scale(ui, self.scale);
            let _ = s.set_focused(self.focused);
            self.session = Some(s);
            self.restart = self.mode() == Mode::Process;
            shared.mark();
            // its nodes need a layout before the size is known
            return true;
        };
        let mut relayout = false;
        let mut changed = dirty;
        if std::mem::take(&mut self.theme_changed) {
            s.read_theme(ui);
            changed = true;
        }
        if self.scale > 0.0 && self.scale != s.view.images.scale {
            s.set_scale(ui, self.scale);
            changed = true;
        }
        if s.fit(ui, &mut relayout).is_some() {
            changed = true;
        }
        let size = s.pty_size();
        if self.sent_size != Some(size) && !relayout {
            self.sent_size = Some(size);
            if let Some(l) = &self.local {
                l.resize(size);
            }
            self.emits.push((actions::RESIZE, Value::from(format!("{} {} {} {}", size.cols, size.rows, size.width_px, size.height_px))));
        }
        if self.restart && !relayout {
            self.restart = false;
            self.start(ui, inbox, shared);
            changed = true;
        }
        let Some(s) = &mut self.session else { return relayout };
        // the output: as much as fits in the budget
        if !inbox.is_empty() {
            let t = Instant::now();
            let mut answers = Vec::new();
            while let Some(bytes) = inbox.pop() {
                answers.extend(s.feed(&bytes));
                if t.elapsed() >= BUDGET {
                    break;
                }
            }
            self.backlog = !inbox.is_empty();
            if self.backlog {
                shared.mark();
            }
            changed = true;
            self.send(&answers);
        } else {
            self.backlog = false;
        }
        let Some(s) = &mut self.session else { return relayout };
        if let Some(t) = s.term.screen.take_title() {
            self.title = t.to_string();
            self.emits.push((actions::TITLE, Value::from(self.title.as_str())));
        }
        if s.term.screen.take_bell() {
            self.emits.push((actions::BELL, Value::Null));
        }
        self.requests();
        // the program ended: its status, once the process is gone
        if inbox.closed.load(Ordering::Acquire)
            && inbox.is_empty()
            && let Some(l) = &mut self.local
            && l.exit.is_none()
        {
            match l.poll_exit() {
                Some(code) => {
                    self.reaping = false;
                    self.emits.push((actions::EXIT, Value::Int(code as i64)));
                }
                None => self.reaping = true,
            }
        }
        let Some(s) = &mut self.session else { return relayout };
        if changed || s.images_loading() {
            let stats = s.sync(ui);
            if after && (stats.rows_changed > 0 || changed) {
                relayout = true;
            }
            if s.images_loading() {
                // decoded images show at a later update
                shared.mark();
            }
        }
        self.origin = s.view.root_origin();
        self.scrollbar = s.view.scrollbar_rect(ui);
        self.ime = s.ime_area().map(|r| Rect::new(r.x - self.origin.0, r.y - self.origin.1, r.width, r.height));
        relayout
    }

    /// Start the program of `command` (process mode).
    fn start(&mut self, ui: &mut Ui, inbox: &Arc<Inbox>, shared: &Arc<Shared>) {
        self.local = None;
        inbox.closed.store(false, Ordering::Release);
        self.reaping = false;
        if self.mode() != Mode::Process {
            return;
        }
        let Some(s) = &mut self.session else { return };
        let c = &self.config;
        let cmd = local::command(&c.command, &c.args, &c.cwd, &c.env);
        let wake = ui.wake_callback();
        let marks = shared.clone();
        let notify: Notify = Arc::new(move || {
            marks.mark();
            if let Some(w) = &wake {
                w();
            }
        });
        match Local::start(&cmd, s.pty_size(), inbox.clone(), notify) {
            Ok(l) => self.local = Some(l),
            Err(e) => {
                let why = if cfg!(target_family = "wasm") {
                    "the web has no pseudo terminals: leave out `command`, and give the terminal the bytes of your transport with rf_terminal::write (rfTerminalWrite)".to_string()
                } else {
                    e.to_string()
                };
                let text = format!("cannot start '{}': {why}", cmd.program);
                // the user sees it in the terminal, the app gets it as an action
                s.feed(format!("\x1b[31m{text}\x1b[0m\r\n").as_bytes());
                self.emits.push((actions::ERROR, Value::from(text)));
            }
        }
    }

    fn info(&self) -> Info {
        let size = self.session.as_ref().map(|s| s.pty_size()).unwrap_or_default();
        let local = self.local.as_ref();
        Info {
            mode: self.mode(),
            cols: size.cols,
            rows: size.rows,
            width_px: size.width_px,
            height_px: size.height_px,
            running: local.is_some_and(|l| l.exit.is_none()),
            exit_code: local.and_then(|l| l.exit),
            pid: local.filter(|l| l.exit.is_none()).map(|l| l.pid),
            title: self.title.clone(),
        }
    }
}

/// The renderfi key as an rf-term key.
fn map_key(k: &renderfi::Key) -> Option<Key> {
    use renderfi::Key as K;
    Some(match k {
        K::Char(c) => Key::Char(*c),
        K::Enter => Key::Enter,
        K::Tab => Key::Tab,
        K::Backspace => Key::Backspace,
        K::Delete => Key::Delete,
        K::Escape => Key::Escape,
        K::Left => Key::Left,
        K::Right => Key::Right,
        K::Up => Key::Up,
        K::Down => Key::Down,
        K::Home => Key::Home,
        K::End => Key::End,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::Insert => Key::Insert,
        K::F(n) => Key::F(*n),
        K::Other(_) => return None,
    })
}

/// The native widget of a `terminal` node.
struct TerminalWidget {
    node: NodeId,
    shared: Arc<Shared>,
    inbox: Arc<Inbox>,
    /// `None` only while the hook works on it.
    state: Option<Box<State>>,
    /// The CSS variables and the text style the theme was read with.
    vars: VarsStamp,
    text_style: Option<(u32, u32, u16)>,
}

impl TerminalWidget {
    fn new(cx: &mut WidgetCx, shared: Arc<Shared>) -> TerminalWidget {
        let node = cx.node();
        shared.terms.lock().unwrap_or_else(|e| e.into_inner()).push(node);
        shared.mark();
        let state = State {
            session: None,
            local: None,
            config: Config::read(cx),
            settings: read_settings(cx),
            scrollback: cx.prop_f32("scrollback").max(0.0) as usize,
            restart: false,
            title: String::new(),
            sent_size: None,
            emits: Vec::new(),
            held: Vec::new(),
            focused: cx.is_focused(),
            blink_on: true,
            blink_next: 0.0,
            scale: cx.pixel_scale(),
            origin: (0.0, 0.0),
            scrollbar: None,
            dragging_bar: false,
            ime: None,
            backlog: false,
            reaping: false,
            theme_changed: false,
        };
        TerminalWidget { node, shared, inbox: Arc::new(Inbox::default()), state: Some(Box::new(state)), vars: VarsStamp::default(), text_style: None }
    }

    /// Run `f` on the state, then do the work after it.
    fn run<R>(&mut self, cx: &mut WidgetCx, f: impl FnOnce(&mut State, &mut WidgetCx) -> R) -> Option<R> {
        let st = self.state.as_deref_mut()?;
        let r = f(st, cx);
        st.after(cx);
        // the view follows at the next update
        self.shared.mark();
        Some(r)
    }
}

impl Drop for TerminalWidget {
    fn drop(&mut self) {
        self.shared.terms.lock().unwrap_or_else(|e| e.into_inner()).retain(|n| *n != self.node);
        if let Some(s) = self.state.as_ref().and_then(|st| st.session.as_ref()) {
            self.shared.dead_images.lock().unwrap_or_else(|e| e.into_inner()).extend(s.view.images.image_names());
        }
        self.shared.mark();
        // (the program, if one runs, is hung up and reaped by Local's drop)
    }
}

impl NativeWidget for TerminalWidget {
    /// The cells are nodes inside the terminal; the node's own background
    /// is CSS. Nothing to paint.
    /// Nothing is drawn here. The engine paints again when the CSS
    /// variables or the text style change: then the theme is read again
    /// (the palette, the font, the cell size) at the next update.
    fn paint(&mut self, cx: &mut WidgetCx, _painter: &mut Painter) {
        let t = cx.text_style();
        let style = Some((t.font_size.to_bits(), t.family.0.0, t.weight));
        let vars = cx.vars_changed(&mut self.vars);
        if (vars || style != self.text_style)
            && let Some(st) = self.state.as_deref_mut()
        {
            self.text_style = style;
            if st.session.is_some() {
                st.theme_changed = true;
                self.shared.mark();
                cx.request_tick();
            }
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        self.run(cx, |st, cx| st.event(cx, event)).unwrap_or(Handled::No)
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        let s = self.state.as_ref()?.session.as_ref()?;
        s.hover().map(|_| "pointer")
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, _changed: &[renderfi::Atom]) {
        let Some(st) = self.state.as_deref_mut() else { return };
        let config = Config::read(cx);
        if config != st.config {
            st.config = config;
            // a new program (or none: the app mode) once the size is known
            st.restart = st.session.is_some();
            st.local = None;
        }
        st.settings = read_settings(cx);
        if let Some(s) = &mut st.session {
            s.set_settings(st.settings.clone());
        }
        self.shared.mark();
    }

    fn access(&self, cx: &WidgetCx, builder: &mut AccessBuilder) {
        let Some(s) = self.state.as_ref().and_then(|st| st.session.as_ref()) else { return };
        let size = cx.size();
        builder.begin(1, "document", "Screen", Rect::new(0.0, 0.0, size.width, size.height));
        builder.value(&crate::session::screen_text(&s.term.screen).0);
        builder.end();
    }

    fn takes_text(&self) -> bool {
        true
    }

    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        // with Ctrl as the edit key (Windows, Linux), Ctrl+C and Ctrl+V go
        // to the program as keys; the terminal copies with Ctrl+Shift+C and
        // pastes with Ctrl+Shift+V or Shift+Insert. With Cmd (macOS) the
        // edit keys never reach the program: they copy and paste.
        if cx.edit_keys() != EditKeys::Mac {
            return Handled::No;
        }
        self.run(cx, |st, cx| match command {
            EditCommand::Copy => match st.session.as_ref().and_then(|s| s.selected_text()) {
                Some(t) => {
                    cx.copy_to_clipboard(t);
                    Handled::Yes
                }
                None => Handled::No,
            },
            EditCommand::Paste => {
                cx.request_paste();
                Handled::Yes
            }
            _ => Handled::No,
        })
        .unwrap_or(Handled::No)
    }

    fn paste(&mut self, cx: &mut WidgetCx, text: &str) -> Handled {
        self.run(cx, |st, _| {
            let Some(s) = &mut st.session else { return Handled::No };
            let bytes = s.paste(text);
            st.send(&bytes);
            Handled::Yes
        })
        .unwrap_or(Handled::No)
    }

    fn selectable(&self) -> Selectable<'_> {
        Selectable::Own
    }

    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        let text = self.state.as_ref()?.session.as_ref()?.selected_text()?;
        Some(Clip { text, html: None })
    }
}

/// Runs the terminals of a UI (see the module docs).
struct TerminalHook {
    shared: Arc<Shared>,
}

impl TerminalHook {
    fn nodes(&self) -> Vec<NodeId> {
        self.shared.terms.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn free_images(&self, ui: &mut Ui) {
        let dead = std::mem::take(&mut *self.shared.dead_images.lock().unwrap_or_else(|e| e.into_inner()));
        for name in dead {
            ui.remove_image(&name);
        }
    }

    /// The hook's work on one terminal. True: lay out again.
    fn process(&self, ui: &mut Ui, node: NodeId, after: bool, dirty: bool) -> bool {
        let Some((Some(mut st), inbox)) = ui.with_native::<TerminalWidget, _>(node, |w, _| (w.state.take(), w.inbox.clone())) else { return false };
        let relayout = st.process(ui, node, &inbox, &self.shared, after, dirty);
        ui.with_native::<TerminalWidget, _>(node, |w, cx| {
            st.after(cx);
            w.state = Some(st);
        });
        relayout
    }
}

impl UiHook for TerminalHook {
    fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
        // drops: files are typed as their quoted paths, text as a paste
        if !matches!(input, Input::Drop { .. }) {
            return None;
        }
        let actions = ui.input(input.clone());
        let terms = self.nodes();
        for a in actions.iter().filter(|a| a.event == "drop" && &*a.name == dropped::DROP_ACTION && terms.contains(&a.node)) {
            let files = ui.drop_data().is_some_and(|(mime, _)| mime.eq_ignore_ascii_case("text/uri-list"));
            let text = dropped::dropped_text(a.payload.as_str().unwrap_or_default(), files);
            ui.with_native::<TerminalWidget, _>(a.node, |w, cx| {
                w.run(cx, |st, _| {
                    if let Some(s) = &mut st.session {
                        let bytes = s.paste(&text);
                        st.send(&bytes);
                    }
                })
            });
        }
        Some(actions)
    }

    fn before_update(&mut self, ui: &mut Ui) {
        if !self.shared.dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        self.free_images(ui);
        for node in self.nodes() {
            self.process(ui, node, false, true);
        }
    }

    fn updated(&mut self, ui: &mut Ui) {
        let terms = self.nodes();
        if terms.is_empty() {
            return;
        }
        // a few rounds: a new terminal builds its view, is laid out, then
        // fits its cells; a grid moved to a whole device pixel is laid out again
        for _ in 0..4 {
            let dirty = self.shared.dirty.swap(false, Ordering::AcqRel);
            let mut relayout = false;
            for &node in &terms {
                relayout |= self.process(ui, node, true, dirty);
            }
            if !relayout {
                break;
            }
            let (w, h) = ui.viewport();
            ui.update(w, h);
        }
    }
}

pub(crate) fn install(ui: &mut Ui) -> Result<(), Error> {
    if ui.has_hook::<TerminalHook>() {
        return Ok(());
    }
    crate::view::prepare(ui);
    let shared = Arc::new(Shared::default());
    let props = vec![
        prop("command", Kind::String, "").with_doc("The program to run on a pseudo terminal ($SHELL: the user's shell). Empty: the app carries the bytes (rf_terminal::write and the term.input action)."),
        prop("args", Kind::String, "").with_doc("The program's arguments, split like a shell does: -c 'echo hi'."),
        prop("cwd", Kind::String, "").with_doc("The program's working directory; empty: the app's."),
        prop("env", Kind::String, "").with_doc("Variables for the program, NAME=value words: LANG=C.UTF-8 'GREETING=hello there'."),
        prop("scrollback", Kind::Int, crate::SCROLLBACK as i64).with_doc("Lines of history kept."),
        prop("word-chars", Kind::String, "").with_doc("Characters that belong to a word for a double click, besides letters and digits."),
        prop("open-links", Kind::Bool, true).with_doc("Ctrl+click on a link sends the term.link action."),
        prop("clipboard-read", Kind::Bool, false).with_doc("Programs may ask for the clipboard (OSC 52): the term.clipboard-read action, which the app answers."),
        prop("clipboard-write", Kind::Bool, true).with_doc("Programs may ask to set the clipboard (OSC 52): the term.clipboard-write action."),
    ];
    let defaults: [(&str, Value); 4] = [("role", Value::from("terminal")), ("label", Value::from("Terminal")), ("focusable", Value::Bool(true)), ("on-drop", Value::from(dropped::DROP_ACTION))];
    let ty = ui.context_mut().add_type(
        crate::TYPE,
        "box",
        "A terminal: with command, a program on a pseudo terminal; without, the app writes the bytes in and gets term.input actions.",
        &defaults,
        props,
    )?;
    let factory_shared = shared.clone();
    ui.make_native(ty, move |cx| Box::new(TerminalWidget::new(cx, factory_shared.clone())));
    ui.add_hook(Box::new(TerminalHook { shared }));
    Ok(())
}

/// Run `f` with the state of a terminal node, out of the widget, with the
/// whole UI; then the widget's work after it.
fn with_state<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut State, &mut Ui, &Arc<Inbox>) -> R) -> Option<R> {
    let (Some(mut st), inbox, shared) = ui.with_native::<TerminalWidget, _>(node, |w, _| (w.state.take(), w.inbox.clone(), w.shared.clone()))? else { return None };
    let r = f(&mut st, ui, &inbox);
    ui.with_native::<TerminalWidget, _>(node, |w, cx| {
        st.after(cx);
        w.state = Some(st);
    });
    shared.mark();
    Some(r)
}

pub(crate) fn write(ui: &mut Ui, node: NodeId, bytes: &[u8]) -> bool {
    let Some(shared) = ui.with_native::<TerminalWidget, _>(node, |w, _| {
        w.inbox.push(bytes.to_vec());
        w.shared.clone()
    }) else {
        return false;
    };
    shared.mark();
    if let Some(wake) = ui.wake_callback() {
        wake();
    }
    true
}

pub(crate) fn send_input(ui: &mut Ui, node: NodeId, bytes: &[u8]) -> bool {
    with_state(ui, node, |st, _, _| st.send(bytes)).is_some()
}

pub(crate) fn clipboard_reply(ui: &mut Ui, node: NodeId, text: Option<&str>) -> bool {
    with_state(ui, node, |st, _, _| {
        if let Some(s) = &mut st.session {
            let bytes = s.clipboard_text(text);
            st.send(&bytes);
        }
    })
    .is_some()
}

pub(crate) fn info(ui: &mut Ui, node: NodeId) -> Option<Info> {
    ui.with_native::<TerminalWidget, _>(node, |w, _| w.state.as_ref().map(|st| st.info())).flatten()
}

pub(crate) fn text(ui: &mut Ui, node: NodeId) -> Option<String> {
    with_session(ui, node, |s| crate::session::screen_text(&s.term.screen).0)
}

pub(crate) fn find(ui: &mut Ui, node: NodeId, needle: &str, how: Find) -> Option<bool> {
    with_session(ui, node, |s| s.find(needle, how))
}

pub(crate) fn with_session<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    with_state(ui, node, |st, _, _| st.session.as_mut().map(f)).flatten()
}

/// Screen readers: the screen as the node's text (`Session::update_access`).
pub(crate) fn update_access(ui: &mut Ui, node: NodeId, on: bool) -> bool {
    with_state(ui, node, |st, ui, _| {
        if let Some(s) = &mut st.session {
            s.update_access(ui, on);
        }
    })
    .is_some()
}

pub(crate) fn key(ui: &mut Ui, node: NodeId, key: Key, mods: Mods, action: KeyAction) -> bool {
    ui.with_native::<TerminalWidget, _>(node, |w, cx| w.run(cx, |st, cx| st.key(cx, key, mods, action)).unwrap_or(false)).unwrap_or(false)
}

