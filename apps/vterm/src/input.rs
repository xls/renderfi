//! Mouse input: selection, links, mouse reports and the wheel.
//!
//! - A drag selects cells; a double click a word; a triple click a line
//!   (a wrapped line counts as one); Alt+drag a rectangle; Shift+click
//!   extends the selection.
//! - When the program asks for the mouse, presses go to it, unless Shift
//!   is held: then the mouse selects (as in xterm).
//! - The link under the mouse (OSC 8, or a URL in the text while Ctrl is
//!   held) is underlined; Ctrl+click opens it.

use crate::links::{self, Hover};
use crate::{Request, Vterm};
use renderfi::Ui;
use rf_term::keys::{self, Key, Mods, MouseButton, MouseEvent};
use rf_term::selection::{Mode, Point, Selection};
use std::time::{Duration, Instant};

/// Clicks closer than this in time make double and triple clicks.
const MULTI_CLICK: Duration = Duration::from_millis(400);

impl Vterm {
    /// The program wants the mouse (and Shift is not held to select anyway).
    pub fn reporting(&self, mods: Mods) -> bool {
        self.term.screen.modes.mouse != rf_term::MouseMode::Off && !mods.shift
    }

    /// The point between cells nearest to (x, y), for drags.
    fn point(&self, ui: &Ui, x: f32, y: f32) -> Point {
        let (cols, rows) = self.size;
        let (col, row) = self.view.cell_at(ui, x, y, cols, rows, true);
        Point { line: self.term.screen.line_number(row), col }
    }

    /// The cell under (x, y).
    fn cell(&self, ui: &Ui, x: f32, y: f32) -> (Point, usize) {
        let (cols, rows) = self.size;
        let (col, row) = self.view.cell_at(ui, x, y, cols, rows, false);
        (Point { line: self.term.screen.line_number(row), col }, row)
    }

    fn mouse(&self, ui: &Ui, button: MouseButton, event: MouseEvent, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        let (cols, rows) = self.size;
        let (col, row) = self.view.cell_at(ui, x, y, cols, rows, false);
        keys::encode_mouse(button, event, col, row, mods, &self.term.screen.modes)
    }

    /// The link under the mouse, if any.
    pub fn hover(&self) -> Option<&Hover> {
        self.hover.as_ref()
    }

    /// Find the link under the mouse again (call when the modifiers change:
    /// URLs in the text are links only while Ctrl is held).
    pub fn update_hover(&mut self, ui: &Ui, mods: Mods) {
        let Some((x, y)) = self.pointer else {
            self.hover = None;
            return;
        };
        let (at, row) = self.cell(ui, x, y);
        let screen = &self.term.screen;
        let cell = screen.view_line(row).cells.get(at.col).copied().unwrap_or_default();
        self.hover = if let Some((link, url)) = screen.cell_link(&cell) {
            Some(Hover { url: url.to_string(), link, span: None })
        } else if mods.ctrl {
            rf_term::selection::url_at(screen, at).map(|(a, b, url)| Hover { url, link: 0, span: Some((a, b)) })
        } else {
            None
        };
    }

    /// The mouse left the window.
    pub fn pointer_left(&mut self) {
        self.pointer = None;
        self.hover = None;
    }

    /// A mouse button went down (logical pixels). Returns bytes to send.
    pub fn pointer_down(&mut self, ui: &Ui, button: MouseButton, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        self.pointer = Some((x, y));
        if button == MouseButton::Left && mods.ctrl {
            self.update_hover(ui, mods);
            if let Some(h) = &self.hover {
                if self.settings.open_links && links::allowed(&h.url) {
                    self.requests.push(Request::OpenUrl(h.url.clone()));
                }
                return Vec::new();
            }
        }
        if self.reporting(mods) {
            self.held = Some(button);
            return self.mouse(ui, button, MouseEvent::Press, x, y, mods);
        }
        if button != MouseButton::Left {
            return Vec::new();
        }
        let (cell, _) = self.cell(ui, x, y);
        let now = Instant::now();
        let count = match self.clicks {
            Some((t, p, n)) if p == cell && now - t < MULTI_CLICK => n % 3 + 1,
            _ => 1,
        };
        self.clicks = Some((now, cell, count));
        let point = self.point(ui, x, y);
        let (screen, chars) = (&self.term.screen, &self.settings.word_chars);
        match &mut self.selection {
            // Shift+click: the selection's free end moves here
            Some(s) if mods.shift && count == 1 => {
                let to = if matches!(s.mode, Mode::Words | Mode::Lines) { cell } else { point };
                s.extend(screen, to, chars);
            }
            sel => {
                *sel = Some(match count {
                    2 => Selection::start(screen, cell, Mode::Words, chars),
                    3 => Selection::start(screen, cell, Mode::Lines, chars),
                    _ => Selection::start(screen, point, if mods.alt { Mode::Block } else { Mode::Cells }, chars),
                });
            }
        }
        self.selecting = true;
        Vec::new()
    }

    pub fn pointer_move(&mut self, ui: &Ui, x: f32, y: f32, mods: Mods) -> Vec<u8> {
        self.pointer = Some((x, y));
        if self.selecting {
            let to = match self.selection.map(|s| s.mode) {
                Some(Mode::Words | Mode::Lines) => self.cell(ui, x, y).0,
                _ => self.point(ui, x, y),
            };
            if let Some(s) = &mut self.selection {
                s.extend(&self.term.screen, to, &self.settings.word_chars);
            }
            return Vec::new();
        }
        self.update_hover(ui, mods);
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
        if self.reporting(mods) && self.held.is_some() {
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
