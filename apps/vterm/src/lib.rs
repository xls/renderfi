//! vterm: a terminal emulator on renderfi.
//!
//! [`Vterm`] joins an rf-term [`Terminal`] and a [`TermView`] and turns
//! input into bytes for the program. It knows no window system and no
//! clipboard, so tests and the headless example use it as is; `main.rs`
//! adds the window, the pty and the clipboard.

pub mod boxdraw;
pub mod demo;
pub mod dropped;
pub mod fonts;
pub mod images;
pub mod termtheme;
pub mod view;

use renderfi::Ui;
use rf_term::Terminal;
use rf_term::keys::{self, Key, Mods, MouseButton, MouseEvent};
use rf_term::selection::{Point, Selection};
pub use view::{Metrics, Palette, SyncStats, TermView};

/// Lines of history kept.
pub const SCROLLBACK: usize = 10_000;

/// What a key press asks of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyResult {
    /// Send these bytes to the program.
    Send(Vec<u8>),
    /// Copy this text to the clipboard (Ctrl+Shift+C).
    Copy(String),
    /// Paste from the clipboard (Ctrl+Shift+V): call [`Vterm::paste`] with the text.
    Paste,
    Nothing,
}

/// A terminal in a renderfi UI.
pub struct Vterm {
    pub term: Terminal,
    pub view: TermView,
    pub selection: Option<Selection>,
    selecting: bool,
    focused: bool,
    /// The mouse button held for mouse reporting.
    held: Option<MouseButton>,
    /// Wheel movement not yet turned into whole lines.
    wheel_rest: f32,
    size: (usize, usize),
}

impl Vterm {
    /// Make the view (the UI's root) and a terminal that fits `width x height`.
    pub fn new(ui: &mut Ui, width: f32, height: f32) -> Vterm {
        let mut view = TermView::new(ui);
        // drops from other apps: renderfi finds this handler and asks for files or text
        let _ = ui.set(view.root, renderfi::atoms::ON_DROP, dropped::DROP_ACTION);
        let (cols, rows) = view.layout(ui, width, height);
        let mut vt = Vterm { term: Terminal::new(cols, rows, SCROLLBACK), view, selection: None, selecting: false, focused: true, held: None, wheel_rest: 0.0, size: (cols, rows) };
        vt.update_cell_px();
        vt
    }

    /// Device pixels per logical pixel (the window's scale). Image sizes
    /// and the pixel sizes reported to programs are in device pixels.
    /// The cell size is in whole device pixels, so it changes with the
    /// scale; call [`Vterm::resize`] after this.
    pub fn set_scale(&mut self, ui: &mut Ui, scale: f32) {
        if scale > 0.0 && scale != self.view.images.scale {
            self.view.set_scale(ui, scale);
            self.update_cell_px();
        }
    }

    fn update_cell_px(&mut self) {
        if let Some(m) = self.view.metrics() {
            let s = self.view.images.scale;
            self.term.screen.set_cell_size_px(m.cell_w * s, m.cell_h * s);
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

    /// Fit a new window size. Returns the new (columns, rows) when they changed.
    pub fn resize(&mut self, ui: &mut Ui, width: f32, height: f32) -> Option<(usize, usize)> {
        let size = self.view.layout(ui, width, height);
        if size == self.size {
            return None;
        }
        self.size = size;
        self.term.screen.resize(size.0, size.1);
        self.update_cell_px();
        Some(size)
    }

    /// Output of the program. Returns answers to send back (device reports).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.term.feed(bytes);
        self.term.screen.take_responses()
    }

    /// Update the nodes from the screen.
    pub fn sync(&mut self, ui: &mut Ui) -> SyncStats {
        rf_trace::zone!("vterm.sync");
        let events = self.term.screen.take_image_events();
        if !events.is_empty() {
            self.view.images.apply_events(ui, events);
        }
        self.view.sync(ui, &self.term.screen, self.selection.as_ref(), self.focused)
    }

    /// Wait until the images being decoded are done, then sync (for tests
    /// and headless use; a window app just syncs again when woken).
    pub fn finish_images(&mut self, ui: &mut Ui, width: f32, height: f32) {
        self.sync(ui);
        let start = std::time::Instant::now();
        while ui.images_loading() > 0 && start.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_micros(200));
            ui.update(width, height);
        }
        ui.update(width, height);
        self.sync(ui);
    }

    pub fn set_focused(&mut self, focused: bool) -> &'static [u8] {
        self.focused = focused;
        keys::encode_focus(focused, &self.term.screen.modes)
    }

    /// A key press.
    pub fn key(&mut self, key: Key, mods: Mods) -> KeyResult {
        let screen = &mut self.term.screen;
        if mods.ctrl && mods.shift {
            match key {
                Key::Char('c') => return self.selected_text().map_or(KeyResult::Nothing, KeyResult::Copy),
                Key::Char('v') => return KeyResult::Paste,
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
        let bytes = keys::encode_key(key, mods, &screen.modes);
        if bytes.is_empty() {
            return KeyResult::Nothing;
        }
        screen.reset_view();
        KeyResult::Send(bytes)
    }

    /// Typed text (characters without Ctrl or Alt).
    pub fn text(&mut self, text: &str) -> Vec<u8> {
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

    /// The program wants the mouse (and Shift is not held to select anyway).
    pub fn reporting(&self, mods: Mods) -> bool {
        self.term.screen.modes.mouse != rf_term::MouseMode::Off && !mods.shift
    }

    fn point(&self, ui: &Ui, x: f32, y: f32) -> Point {
        let (cols, rows) = self.size;
        let (col, row) = self.view.cell_at(ui, x, y, cols, rows, true);
        Point { line: self.term.screen.line_number(row), col }
    }

    fn mouse(&self, ui: &Ui, button: MouseButton, event: MouseEvent, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        let (cols, rows) = self.size;
        let (col, row) = self.view.cell_at(ui, x, y, cols, rows, false);
        keys::encode_mouse(button, event, col, row, mods, &self.term.screen.modes)
    }

    /// A mouse button went down (logical pixels). Returns bytes to send.
    pub fn pointer_down(&mut self, ui: &Ui, button: MouseButton, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        if self.reporting(mods) {
            self.held = Some(button);
            return self.mouse(ui, button, MouseEvent::Press, x, y, mods);
        }
        if button == MouseButton::Left {
            self.selection = Some(Selection::new(self.point(ui, x, y)));
            self.selecting = true;
        }
        Vec::new()
    }

    pub fn pointer_move(&mut self, ui: &Ui, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        if self.selecting {
            let p = self.point(ui, x, y);
            if let Some(s) = &mut self.selection {
                s.head = p;
            }
            return Vec::new();
        }
        if self.reporting(mods) {
            return self.mouse(ui, self.held.unwrap_or(MouseButton::None), MouseEvent::Motion, x, y, mods);
        }
        Vec::new()
    }

    pub fn pointer_up(&mut self, ui: &Ui, button: MouseButton, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        if self.selecting && button == MouseButton::Left {
            self.selecting = false;
            if self.selection.is_some_and(|s| s.is_empty()) {
                self.selection = None;
            }
            return Vec::new();
        }
        if self.reporting(mods) {
            self.held = None;
            return self.mouse(ui, button, MouseEvent::Release, x, y, mods);
        }
        Vec::new()
    }

    /// Wheel movement in logical pixels (positive `dy`: towards later lines).
    /// Scrolls the history, or goes to the program as mouse wheel events
    /// (when it asked for the mouse) or arrow keys (on the alternate screen).
    pub fn wheel(&mut self, ui: &Ui, dy: f32, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        let cell_h = self.view.metrics().map_or(16.0, |m| m.cell_h);
        self.wheel_rest += dy / cell_h;
        let lines = self.wheel_rest.trunc() as isize;
        if lines == 0 {
            return Vec::new();
        }
        self.wheel_rest -= lines as f32;
        let mut out = Vec::new();
        if self.reporting(mods) {
            let b = if lines < 0 { MouseButton::WheelUp } else { MouseButton::WheelDown };
            for _ in 0..lines.unsigned_abs() {
                out.extend(self.mouse(ui, b, MouseEvent::Press, x, y, mods));
            }
        } else if self.term.screen.is_alt_screen() {
            let k = if lines < 0 { Key::Up } else { Key::Down };
            for _ in 0..lines.unsigned_abs() {
                out.extend(keys::encode_key(k, Mods::default(), &self.term.screen.modes));
            }
        } else {
            self.term.screen.scroll_view(-lines);
        }
        out
    }
}

/// Fonts for characters the bundled fonts lack (CJK), when the system has
/// them at a usual place. Best effort until renderfi has system font
/// fallback: the fonts are added to the fallback chain.
pub fn add_fallback_fonts(ui: &mut Ui) -> Vec<String> {
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
    ];
    let mut added = Vec::new();
    for path in CANDIDATES {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let Ok(font) = renderfi::Font::from_bytes(bytes) else { continue };
        let fonts = ui.fonts_mut();
        let id = fonts.add(font);
        let mut chain = fonts.fallbacks().to_vec();
        chain.push(id);
        fonts.set_fallbacks(chain);
        added.push(path.to_string());
        break;
    }
    added
}
