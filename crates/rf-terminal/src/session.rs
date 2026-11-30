//! A terminal session: an rf-term [`Terminal`] and a [`TermView`].
//!
//! [`Session`] turns input into bytes for the program. It knows no window
//! system and no transport: what it needs from the platform (the
//! clipboard, opening a link) comes out as [`Request`]s, and the bytes for
//! the program are returned. The `terminal` widget (`crate::widget`) and
//! apps that are only a terminal use it; so do the tests.
//!
//! Mouse input (selection, links) is in `input.rs`.

use crate::links::Hover;
use crate::view::{self, SyncStats, TermView};
use renderfi::{NodeId, Ui};
use rf_term::keys::{self, Key, KeyAction, Mods, MouseButton};
use rf_term::selection::{Point, Selection};
use rf_term::{ClipboardPolicy, ClipboardRequest, Terminal};
use std::collections::VecDeque;
use std::time::Duration;
use renderfi::time::Instant;

/// Lines of history kept.
pub const SCROLLBACK: usize = 10_000;

/// What a key press asks of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyResult {
    /// Send these bytes to the program.
    Send(Vec<u8>),
    /// Copy this text to the clipboard (Ctrl+Shift+C).
    Copy(String),
    /// Paste from the clipboard (Ctrl+Shift+V): ask the platform for the
    /// clipboard and give the answer to [`Session::clipboard_text`].
    Paste,
    Nothing,
}

/// Something only the app can do, from [`Session::take_requests`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Put text on the clipboard, or with `primary` on the primary
    /// selection (the program asked, with OSC 52; targets `p` and `s` are primary).
    SetClipboard { text: String, primary: bool },
    /// Ask the platform for the clipboard's text and give the answer to
    /// [`Session::clipboard_text`] (the program asked, with OSC 52).
    ReadClipboard,
    /// Open a link (Ctrl+click): see [`crate::links::open`].
    OpenUrl(String),
}

/// Who waits for a clipboard answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waiter {
    Paste,
    /// An OSC 52 read with this selection letter.
    Osc52(u8),
}

/// Choices of the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Characters that belong to a word for double-click selection,
    /// besides letters and digits.
    pub word_chars: String,
    /// Ctrl+click opens links (with `xdg-open`).
    pub open_links: bool,
    /// What programs may do with the clipboard (OSC 52). Reading is off
    /// by default.
    pub clipboard: ClipboardPolicy,
    /// How long a program may hold the picture with synchronized output
    /// (mode 2026) before it is shown anyway.
    pub sync_timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { word_chars: rf_term::selection::WORD_CHARS.into(), open_links: true, clipboard: ClipboardPolicy::default(), sync_timeout: Duration::from_millis(150) }
    }
}

/// What screen readers were last given of the screen: its version, the
/// view offset and the cursor.
type AccessSeen = (u64, usize, Option<(usize, usize)>);

/// A terminal in a renderfi UI.
pub struct Session {
    pub term: Terminal,
    pub view: TermView,
    pub selection: Option<Selection>,
    pub(crate) settings: Settings,
    pub(crate) selecting: bool,
    pub(crate) focused: bool,
    /// The mouse button held for mouse reporting.
    pub(crate) held: Option<MouseButton>,
    /// The last left press, for double and triple clicks: time, cell, count.
    pub(crate) clicks: Option<(Instant, Point, u32)>,
    /// The link under the mouse.
    pub(crate) hover: Option<Hover>,
    /// Where the mouse is (logical pixels).
    pub(crate) pointer: Option<(f32, f32)>,
    /// Wheel movement not yet turned into whole lines.
    pub(crate) wheel_rest: f32,
    pub(crate) size: (usize, usize),
    pub(crate) requests: Vec<Request>,
    waiters: VecDeque<Waiter>,
    /// The key just sent as an escape code (kitty "all keys"): its text,
    /// which comes next, is not sent again.
    pub(crate) swallow_text: bool,
    /// The input method's text being composed.
    pub(crate) preedit: String,
    /// Since when synchronized output holds the picture.
    pub(crate) held_since: Option<Instant>,
    /// What screen readers were last given: screen version, view offset
    /// and cursor (None while no screen reader listens).
    pub(crate) access_seen: Option<AccessSeen>,
    /// The session is the whole UI ([`Session::new`]): it sets the UI's
    /// input method area itself.
    pub(crate) standalone: bool,
}

impl Session {
    /// Make the view (the UI's root) and a terminal that fits `width x
    /// height`: for an app that is only a terminal.
    pub fn new(ui: &mut Ui, width: f32, height: f32) -> Session {
        let mut view = TermView::new(ui);
        // drops from other apps: renderfi finds this handler and asks for files or text
        let _ = ui.set(view.root, renderfi::atoms::ON_DROP, crate::dropped::DROP_ACTION);
        let (cols, rows) = view.layout(ui, width, height);
        let mut s = Session::with_view(view, cols, rows, SCROLLBACK);
        s.standalone = true;
        s
    }

    /// Make the view inside `node` (after an update, so its CSS is known)
    /// and a terminal of the cells that fit there. The node is laid out
    /// again at the next update; then [`Session::fit`] gives the real size.
    pub fn attach(ui: &mut Ui, node: NodeId, scrollback: usize) -> Session {
        let mut view = TermView::new_in(ui, node);
        view.read_theme(ui);
        let ((cols, rows), _) = view.fit(ui);
        Session::with_view(view, cols, rows, scrollback)
    }

    fn with_view(view: TermView, cols: usize, rows: usize, scrollback: usize) -> Session {
        let shape = view.default_cursor;
        let mut vt = Session {
            term: Terminal::new(cols, rows, scrollback),
            view,
            selection: None,
            settings: Settings::default(),
            selecting: false,
            focused: true,
            held: None,
            clicks: None,
            hover: None,
            pointer: None,
            wheel_rest: 0.0,
            size: (cols, rows),
            requests: Vec::new(),
            waiters: VecDeque::new(),
            swallow_text: false,
            preedit: String::new(),
            held_since: None,
            access_seen: None,
            standalone: false,
        };
        vt.term.screen.modes.cursor_shape = shape;
        vt.update_cell_px();
        vt.update_theme_colors();
        vt
    }

    /// The cells that fit the view's place in the last layout. Returns the
    /// new (columns, rows) when they changed: the text is reflowed and a
    /// selection is cleared. `relayout` comes back true when the view moved
    /// its grid to a whole device pixel: lay out again.
    pub fn fit(&mut self, ui: &mut Ui, relayout: &mut bool) -> Option<(usize, usize)> {
        let (size, moved) = self.view.fit(ui);
        *relayout |= moved;
        self.apply_size(size)
    }

    fn apply_size(&mut self, size: (usize, usize)) -> Option<(usize, usize)> {
        if size == self.size {
            return None;
        }
        self.size = size;
        self.term.screen.resize(size.0, size.1);
        self.selection = None;
        self.selecting = false;
        self.hover = None;
        self.update_cell_px();
        Some(size)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.term.screen.set_clipboard_policy(settings.clipboard);
        self.settings = settings;
    }

    /// Device pixels per logical pixel (the window's scale). Image sizes
    /// and the pixel sizes reported to programs are in device pixels.
    /// The cell size is in whole device pixels, so it changes with the
    /// scale; call [`Session::resize`] after this.
    pub fn set_scale(&mut self, ui: &mut Ui, scale: f32) {
        if scale > 0.0 && scale != self.view.images.scale {
            self.view.set_scale(ui, scale);
            self.update_cell_px();
        }
    }

    /// Read the theme again (after a stylesheet change).
    pub fn read_theme(&mut self, ui: &mut Ui) {
        self.view.read_theme(ui);
        self.update_cell_px();
        self.update_theme_colors();
    }

    fn update_cell_px(&mut self) {
        if let Some(m) = self.view.metrics() {
            let s = self.view.images.scale;
            self.term.screen.set_cell_size_px(m.cell_w * s, m.cell_h * s);
        }
    }

    /// The colors programs get when they ask (OSC 10, 11, 12).
    fn update_theme_colors(&mut self) {
        if let Some(p) = self.view.palette() {
            self.term.screen.set_theme_colors(p.fg & 0xFF_FFFF, p.bg & 0xFF_FFFF, p.cursor & 0xFF_FFFF);
        }
    }

    /// The window size for the pty: cells, and pixels on the device.
    pub fn pty_size(&self) -> rf_term::pty::Size {
        let (cols, rows) = self.size;
        let (cw, ch) = self.term.screen.cell_size_px();
        rf_term::pty::Size { cols: cols as u16, rows: rows as u16, width_px: (cols as f32 * cw).round() as u16, height_px: (rows as f32 * ch).round() as u16 }
    }

    /// Columns and rows.
    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    /// Fit a new window size. Returns the new (columns, rows) when they
    /// changed. The text is reflowed; a selection is cleared.
    pub fn resize(&mut self, ui: &mut Ui, width: f32, height: f32) -> Option<(usize, usize)> {
        let size = self.view.layout(ui, width, height);
        self.apply_size(size)
    }

    /// Output of the program. Returns answers to send back (device reports).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.term.feed(bytes);
        for r in self.term.screen.take_clipboard_requests() {
            match r {
                ClipboardRequest::Set { text, target } => self.requests.push(Request::SetClipboard { text, primary: matches!(target, b'p' | b's') }),
                ClipboardRequest::Get { target } => {
                    self.waiters.push_back(Waiter::Osc52(target));
                    self.requests.push(Request::ReadClipboard);
                }
            }
        }
        self.term.screen.take_responses()
    }

    /// What the app should do for the terminal (clipboard, links).
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// The platform's answer to a clipboard read ([`KeyResult::Paste`] or
    /// [`Request::ReadClipboard`]), in the order asked. Returns the bytes
    /// to send to the program.
    pub fn clipboard_text(&mut self, text: Option<&str>) -> Vec<u8> {
        match self.waiters.pop_front() {
            Some(Waiter::Paste) => text.map_or(Vec::new(), |t| self.paste(t)),
            Some(Waiter::Osc52(target)) => {
                self.term.screen.clipboard_reply(target, text.unwrap_or(""));
                self.term.screen.take_responses()
            }
            None => Vec::new(),
        }
    }

    /// Update the nodes from the screen. While the program draws a frame
    /// with synchronized output (mode 2026), nothing changes until it ends
    /// or [`Settings::sync_timeout`] passes (see [`Session::wake_at`]).
    pub fn sync(&mut self, ui: &mut Ui) -> SyncStats {
        rf_trace::zone!("terminal.sync");
        if self.term.screen.modes.synchronized {
            let since = *self.held_since.get_or_insert_with(Instant::now);
            if since.elapsed() < self.settings.sync_timeout {
                return SyncStats { held: true, ..SyncStats::default() };
            }
        } else {
            self.held_since = None;
        }
        let events = self.term.screen.take_image_events();
        if !events.is_empty() {
            self.view.images.apply_events(ui, events);
        }
        let stats = self.view.sync(ui, &self.term.screen, &view::Overlay { selection: self.selection.as_ref(), hover: self.hover.as_ref(), preedit: &self.preedit, focused: self.focused });
        if self.standalone {
            // the input method's candidate window goes next to the cursor
            ui.set_ime_area(self.ime_area());
        }
        stats
    }

    /// Where the input method's candidate window goes: the cursor's cell,
    /// in the layout's logical pixels.
    pub fn ime_area(&self) -> Option<renderfi::Rect> {
        let (x, y) = self.term.screen.view_cursor()?;
        self.view.cell_rect(x, y).map(|(x, y, w, h)| renderfi::Rect::new(x, y, w, h))
    }

    /// True when the session holds images that are still being decoded:
    /// sync again when they are done.
    pub fn images_loading(&self) -> bool {
        self.view.images.loading() > 0
    }

    /// The focus as the cursor shows it (filled or hollow).
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Screen readers: the screen becomes the text of the terminal node
    /// (`value-text`, one line per row) and the cursor its caret
    /// (`caret-offset`). Call after [`Session::sync`] with `on` true while a
    /// screen reader listens (`Bridge::is_active`); nothing is done while
    /// it is off, or while the screen and the cursor did not change. The
    /// bridge announces new output as text inserted (at most a few times
    /// a second while output streams).
    pub fn update_access(&mut self, ui: &mut Ui, on: bool) {
        if !on {
            self.access_seen = None;
            return;
        }
        let s = &self.term.screen;
        let seen = Some((s.version(), s.view_offset(), s.view_cursor()));
        if self.access_seen == seen {
            return;
        }
        self.access_seen = seen;
        let (text, caret) = screen_text(s);
        let _ = ui.set(self.view.root, renderfi::atoms::VALUE_TEXT, text);
        let _ = ui.set(self.view.root, renderfi::atoms::CARET_OFFSET, caret.map_or(-1, |c| c as i64));
    }

    /// When the loop must wake up for the terminal: a frame held by
    /// synchronized output is shown at this time at the latest.
    pub fn wake_at(&self) -> Option<Instant> {
        self.held_since.filter(|_| self.term.screen.modes.synchronized).map(|t| t + self.settings.sync_timeout)
    }

    /// Wait until the images being decoded are done, then sync (for tests
    /// and headless use; a window app just syncs again when woken).
    pub fn finish_images(&mut self, ui: &mut Ui, width: f32, height: f32) {
        self.sync(ui);
        let start = Instant::now();
        while ui.images_loading() > 0 && start.elapsed().as_secs() < 30 {
            std::thread::sleep(Duration::from_micros(200));
            ui.update(width, height);
        }
        ui.update(width, height);
        self.sync(ui);
    }

    pub fn set_focused(&mut self, focused: bool) -> &'static [u8] {
        self.focused = focused;
        keys::encode_focus(focused, &self.term.screen.modes)
    }

    /// The input method's text being composed: shown at the cursor
    /// (underlined) until it is committed as text or cleared (empty).
    pub fn set_preedit(&mut self, text: &str) {
        if text != self.preedit {
            self.preedit = text.to_string();
        }
    }

    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    /// A key press.
    pub fn key(&mut self, key: Key, mods: Mods) -> KeyResult {
        self.key_event(key, mods, KeyAction::Press)
    }

    /// A key press, repeat or release. Releases go to the program only
    /// when it asked for them (kitty keyboard protocol).
    pub fn key_event(&mut self, key: Key, mods: Mods, action: KeyAction) -> KeyResult {
        let screen = &mut self.term.screen;
        if action != KeyAction::Release {
            if mods.ctrl && mods.shift && !mods.alt {
                match key {
                    Key::Char('c') => return self.selected_text().map_or(KeyResult::Nothing, KeyResult::Copy),
                    Key::Char('v') => {
                        self.waiters.push_back(Waiter::Paste);
                        return KeyResult::Paste;
                    }
                    _ => {}
                }
            }
            if mods.shift && !mods.ctrl && !screen.is_alt_screen() {
                let page = screen.rows() as isize - 1;
                match key {
                    Key::PageUp => {
                        screen.scroll_view(page);
                        return KeyResult::Nothing;
                    }
                    Key::PageDown => {
                        screen.scroll_view(-page);
                        return KeyResult::Nothing;
                    }
                    _ => {}
                }
            }
        }
        let bytes = keys::encode_key_event(key, mods, action, &screen.modes);
        // with "all keys as escape codes" the text of a text key is in the code
        self.swallow_text = matches!(key, Key::Char(_)) && action != KeyAction::Release && !bytes.is_empty() && !mods.ctrl && !mods.alt && screen.modes.keyboard & keys::kitty::ALL_KEYS != 0;
        if bytes.is_empty() {
            return KeyResult::Nothing;
        }
        if action != KeyAction::Release && !matches!(key, Key::Shift | Key::Ctrl | Key::Alt | Key::Super) {
            screen.reset_view();
        }
        KeyResult::Send(bytes)
    }

    /// Typed text (characters without Ctrl or Alt, and input method commits).
    pub fn text(&mut self, text: &str) -> Vec<u8> {
        if std::mem::take(&mut self.swallow_text) {
            return Vec::new();
        }
        self.term.screen.reset_view();
        keys::encode_text(text)
    }

    /// Clipboard text to paste: the bytes to send.
    pub fn paste(&mut self, text: &str) -> Vec<u8> {
        self.term.screen.reset_view();
        keys::encode_paste(text, &self.term.screen.modes)
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection.filter(|s| !s.is_empty()).map(|s| s.text(&self.term.screen))
    }
}

/// The rows in view as text, one line per row (trailing spaces cut, but
/// not those before the cursor), and
/// the cursor as a character offset in it (None when hidden or scrolled
/// away).
pub fn screen_text(s: &rf_term::screen::Screen) -> (String, Option<usize>) {
    let (mut text, mut caret, mut chars) = (String::new(), None, 0);
    let cursor = s.view_cursor();
    for y in 0..s.rows() {
        let row = s.view_line(y);
        let line = match cursor.filter(|c| c.1 == y) {
            // the cursor's row keeps the spaces before the cursor
            Some((x, _)) => {
                let head = row.text(0, x, false);
                caret = Some(chars + head.chars().count());
                head + &row.text(x, row.cells.len(), true)
            }
            None => row.text(0, row.cells.len(), true),
        };
        if y > 0 {
            text.push('\n');
        }
        text.push_str(&line);
        chars += line.chars().count() + 1;
    }
    (text, caret)
}
