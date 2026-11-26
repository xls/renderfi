//! The screen model: the cell grid, the cursor, modes, scrollback and the
//! alternate screen. [`Screen`] implements [`Perform`], so the parser drives
//! it directly.

use crate::cell::{Attr, Cell, Color, Row, flags};
use crate::parser::{Params, Perform};
use crate::width::char_width;
use std::collections::VecDeque;

/// How mouse events are reported to the program (DECSET 9/1000/1002/1003).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MouseMode {
    #[default]
    Off,
    /// Presses only (X10, mode 9).
    Press,
    /// Presses and releases (mode 1000).
    Click,
    /// Also motion while a button is held (mode 1002).
    Drag,
    /// All motion (mode 1003).
    Motion,
}

/// Cursor shape (DECSCUSR).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

/// Terminal modes that change how input is encoded or how output looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    /// DECCKM: arrows send `ESC O x` instead of `ESC [ x`.
    pub app_cursor: bool,
    /// DECKPAM: application keypad.
    pub app_keypad: bool,
    /// DECAWM.
    pub autowrap: bool,
    /// DECOM: cursor rows count from the top margin.
    pub origin: bool,
    /// IRM: printing shifts the rest of the line right.
    pub insert: bool,
    /// LNM: line feed also returns the carriage.
    pub newline: bool,
    /// DECTCEM.
    pub cursor_visible: bool,
    /// Cursor blinks (DECSCUSR odd values, or mode 12).
    pub cursor_blink: bool,
    pub cursor_shape: CursorShape,
    /// Mode 2004: pasted text is wrapped in `ESC [200~` .. `ESC [201~`.
    pub bracketed_paste: bool,
    pub mouse: MouseMode,
    /// Mode 1006: SGR mouse encoding.
    pub mouse_sgr: bool,
    /// Mode 1004: send focus in/out.
    pub focus_events: bool,
}

impl Default for Modes {
    fn default() -> Self {
        Modes {
            app_cursor: false,
            app_keypad: false,
            autowrap: true,
            origin: false,
            insert: false,
            newline: false,
            cursor_visible: true,
            cursor_blink: true,
            cursor_shape: CursorShape::Block,
            bracketed_paste: false,
            mouse: MouseMode::Off,
            mouse_sgr: false,
            focus_events: false,
        }
    }
}

/// Character sets that can be designated to G0/G1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Charset {
    #[default]
    Ascii,
    /// DEC special graphics: line drawing (`ESC ( 0`).
    LineDrawing,
}

#[derive(Clone, Copy, Debug, Default)]
struct Cursor {
    x: usize,
    y: usize,
    attr: Attr,
    /// The last column was written: the next character wraps first.
    pending_wrap: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Saved {
    cursor: Cursor,
    origin: bool,
    charsets: [Charset; 2],
    shift: usize,
}

/// The terminal screen.
pub struct Screen {
    cols: usize,
    rows: usize,
    /// The active grid (`rows` lines).
    grid: VecDeque<Row>,
    /// The inactive grid: the primary one while the alternate screen is shown.
    other: VecDeque<Row>,
    alt_active: bool,
    scrollback: VecDeque<Row>,
    scrollback_limit: usize,
    /// Lines dropped off the top of the scrollback so far (keeps line
    /// numbers of the selection stable).
    dropped: u64,
    cursor: Cursor,
    /// DECSC state for the primary [0] and alternate [1] screens.
    saved: [Saved; 2],
    /// Scroll region, inclusive.
    top: usize,
    bottom: usize,
    pub modes: Modes,
    tabs: Vec<bool>,
    charsets: [Charset; 2],
    /// 0: G0 is in use, 1: G1 (SO/SI).
    shift: usize,
    title: String,
    title_changed: bool,
    bell: bool,
    /// Bytes the terminal answers (device reports); the app writes them to the pty.
    responses: Vec<u8>,
    /// How many lines the view is scrolled back into the scrollback.
    view_offset: usize,
    last_char: Option<char>,
    /// Finds the edges of grapheme clusters in the printed text.
    breaker: rf_text::grapheme::Breaker,
    /// The cell (x, y) of the character printed last, while nothing but
    /// printing happened since: a character that continues its cluster
    /// joins that cell.
    cluster_cell: Option<(usize, usize)>,
    /// Bumped by every change that can change the picture.
    version: u64,
}

impl Screen {
    /// A screen of `cols x rows` cells keeping up to `scrollback` lines.
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Screen {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let blank = Cell::default();
        Screen {
            cols,
            rows,
            grid: (0..rows).map(|_| Row::new(cols, blank)).collect(),
            other: (0..rows).map(|_| Row::new(cols, blank)).collect(),
            alt_active: false,
            scrollback: VecDeque::new(),
            scrollback_limit: scrollback,
            dropped: 0,
            cursor: Cursor::default(),
            saved: [Saved::default(); 2],
            top: 0,
            bottom: rows - 1,
            modes: Modes::default(),
            tabs: default_tabs(cols),
            charsets: [Charset::Ascii; 2],
            shift: 0,
            title: String::new(),
            title_changed: false,
            bell: false,
            responses: Vec::new(),
            view_offset: 0,
            last_char: None,
            breaker: Default::default(),
            cluster_cell: None,
            version: 1,
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }
    pub fn rows(&self) -> usize {
        self.rows
    }
    /// Changes whenever the picture may have changed.
    pub fn version(&self) -> u64 {
        self.version
    }
    /// Cursor column and row on the screen (not the view).
    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor.x, self.cursor.y)
    }
    /// The current attributes (what SGR set).
    pub fn attr(&self) -> Attr {
        self.cursor.attr
    }
    pub fn is_alt_screen(&self) -> bool {
        self.alt_active
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    /// The title, if it changed since the last call.
    pub fn take_title(&mut self) -> Option<&str> {
        std::mem::take(&mut self.title_changed).then_some(self.title.as_str())
    }
    /// True once after BEL.
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell)
    }
    /// Answers to device queries; write them to the pty.
    pub fn take_responses(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.responses)
    }
    /// Lines in the scrollback.
    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }
    /// Line `y` of the screen (not the view).
    pub fn line(&self, y: usize) -> &Row {
        &self.grid[y]
    }

    // ---- the view: what is shown, with scrollback -------------------------

    /// How far the view is scrolled back (0: the live screen).
    pub fn view_offset(&self) -> usize {
        self.view_offset
    }
    /// Scroll the view: positive `lines` go back in history. The alternate
    /// screen has no history.
    pub fn scroll_view(&mut self, lines: isize) {
        let max = if self.alt_active { 0 } else { self.scrollback.len() };
        let v = (self.view_offset as isize + lines).clamp(0, max as isize) as usize;
        if v != self.view_offset {
            self.view_offset = v;
            self.version += 1;
        }
    }
    /// Back to the live screen.
    pub fn reset_view(&mut self) {
        self.scroll_view(-(self.view_offset as isize));
    }
    /// Row `y` of the view (scrollback lines may be shorter or longer than `cols`).
    pub fn view_line(&self, y: usize) -> &Row {
        let sb = if self.alt_active { 0 } else { self.view_offset };
        if y < sb {
            &self.scrollback[self.scrollback.len() - sb + y]
        } else {
            &self.grid[y - sb]
        }
    }
    /// The cursor's row in the view, if it is visible there.
    pub fn view_cursor(&self) -> Option<(usize, usize)> {
        let y = self.cursor.y + self.view_offset;
        (self.modes.cursor_visible && y < self.rows).then_some((self.cursor.x, y))
    }

    /// A stable number for view row `y`: it stays with the line while the
    /// line scrolls into the scrollback (for selections).
    pub fn line_number(&self, y: usize) -> u64 {
        let first_view = self.scrollback.len() - if self.alt_active { 0 } else { self.view_offset };
        self.dropped + (first_view + y) as u64
    }
    /// The view row showing line number `n`, if it is in view.
    pub fn view_row_of(&self, n: u64) -> Option<usize> {
        let first = self.line_number(0);
        (n >= first && n < first + self.rows as u64).then(|| (n - first) as usize)
    }
    /// The line with number `n` (see [`Screen::line_number`]), if it still exists.
    pub fn line_by_number(&self, n: u64) -> Option<&Row> {
        let i = n.checked_sub(self.dropped)? as usize;
        let sb = self.scrollback.len();
        if self.alt_active {
            // the alternate screen has no history: only its own lines
            return i.checked_sub(sb).and_then(|y| self.grid.get(y));
        }
        if i < sb { self.scrollback.get(i) } else { self.grid.get(i - sb) }
    }

    // ---- size ---------------------------------------------------------------

    /// Change the size. Lines are cut or padded (no reflow). When the
    /// screen gets shorter, lines above the cursor go to the scrollback;
    /// when it gets taller, lines come back from it.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        let blank = Cell::default();
        for row in self.grid.iter_mut().chain(self.other.iter_mut()) {
            resize_row(row, cols, blank);
        }
        // the primary screen keeps history; the alternate one does not
        let (mut primary, mut alt) = if self.alt_active { (std::mem::take(&mut self.other), std::mem::take(&mut self.grid)) } else { (std::mem::take(&mut self.grid), std::mem::take(&mut self.other)) };
        let mut primary_y = if self.alt_active { self.saved[0].cursor.y } else { self.cursor.y };
        let mut alt_y = if self.alt_active { self.cursor.y } else { 0 };
        // primary: keep the cursor line on screen
        while primary.len() > rows {
            // drop empty lines below the cursor first
            if primary.len() - 1 > primary_y && primary.back().is_some_and(|r| r.cells.iter().all(|c| *c == blank)) {
                primary.pop_back();
            } else {
                let r = primary.pop_front().unwrap();
                self.push_scrollback(r);
                primary_y = primary_y.saturating_sub(1);
            }
        }
        while primary.len() < rows {
            match self.scrollback.pop_back() {
                Some(mut r) => {
                    resize_row(&mut r, cols, blank);
                    primary.push_front(r);
                    primary_y += 1;
                }
                None => primary.push_back(Row::new(cols, blank)),
            }
        }
        while alt.len() > rows {
            if alt.len() - 1 > alt_y {
                alt.pop_back();
            } else {
                alt.pop_front();
                alt_y = alt_y.saturating_sub(1);
            }
        }
        while alt.len() < rows {
            alt.push_back(Row::new(cols, blank));
        }
        if self.alt_active {
            self.grid = alt;
            self.other = primary;
            self.cursor.y = alt_y;
            self.saved[0].cursor.y = primary_y.min(rows - 1);
        } else {
            self.grid = primary;
            self.other = alt;
            self.cursor.y = primary_y;
        }
        self.cols = cols;
        self.rows = rows;
        self.cursor.x = self.cursor.x.min(cols - 1);
        self.cursor.y = self.cursor.y.min(rows - 1);
        self.cursor.pending_wrap = false;
        for s in &mut self.saved {
            s.cursor.x = s.cursor.x.min(cols - 1);
            s.cursor.y = s.cursor.y.min(rows - 1);
        }
        self.top = 0;
        self.bottom = rows - 1;
        let old = self.tabs.len();
        self.tabs.resize(cols, false);
        for x in old..cols {
            self.tabs[x] = x % 8 == 0;
        }
        self.view_offset = self.view_offset.min(self.scrollback.len());
        self.version += 1;
    }

    // ---- helpers --------------------------------------------------------------

    fn blank(&self) -> Cell {
        Cell::blank(self.cursor.attr)
    }

    fn push_scrollback(&mut self, row: Row) {
        if self.scrollback_limit == 0 {
            return;
        }
        if self.scrollback.len() >= self.scrollback_limit {
            self.scrollback.pop_front();
            self.dropped += 1;
        }
        self.scrollback.push_back(row);
    }

    /// A blank row for the bottom, reusing the oldest scrollback line when
    /// the scrollback is full (no allocation in steady state).
    fn take_row(&mut self, blank: Cell) -> Row {
        let mut r = if self.scrollback.len() >= self.scrollback_limit && !self.scrollback.is_empty() {
            self.dropped += 1;
            self.scrollback.pop_front().unwrap()
        } else {
            Row::default()
        };
        r.reset(self.cols, blank);
        r
    }

    /// Scroll the region up by `n` lines (content moves up).
    fn scroll_up(&mut self, n: usize) {
        let n = n.min(self.bottom - self.top + 1);
        let blank = self.blank();
        if self.top == 0 && self.bottom == self.rows - 1 && !self.alt_active {
            for _ in 0..n {
                let new = self.take_row(blank);
                let old = self.grid.pop_front().unwrap();
                self.grid.push_back(new);
                self.push_scrollback(old);
            }
            if self.view_offset > 0 {
                // keep the scrolled-back view still
                self.view_offset = (self.view_offset + n).min(self.scrollback.len());
            }
        } else {
            for _ in 0..n {
                let mut r = self.grid.remove(self.top).unwrap();
                r.reset(self.cols, blank);
                self.grid.insert(self.bottom, r);
            }
        }
        self.version += 1;
    }

    /// Scroll the region down by `n` lines (content moves down).
    fn scroll_down(&mut self, n: usize) {
        let n = n.min(self.bottom - self.top + 1);
        let blank = self.blank();
        for _ in 0..n {
            let mut r = self.grid.remove(self.bottom).unwrap();
            r.reset(self.cols, blank);
            self.grid.insert(self.top, r);
        }
        self.version += 1;
    }

    /// Line feed: down one line, scrolling at the bottom margin.
    fn index(&mut self) {
        if self.cursor.y == self.bottom {
            self.scroll_up(1);
        } else if self.cursor.y + 1 < self.rows {
            self.cursor.y += 1;
        }
        self.cursor.pending_wrap = false;
    }

    fn reverse_index(&mut self) {
        if self.cursor.y == self.top {
            self.scroll_down(1);
        } else if self.cursor.y > 0 {
            self.cursor.y -= 1;
        }
        self.cursor.pending_wrap = false;
    }

    fn goto(&mut self, x: usize, y: usize) {
        let (min_y, max_y) = if self.modes.origin { (self.top, self.bottom) } else { (0, self.rows - 1) };
        self.cursor.x = x.min(self.cols - 1);
        self.cursor.y = (y + if self.modes.origin { self.top } else { 0 }).clamp(min_y, max_y);
        self.cursor.pending_wrap = false;
    }

    fn goto_y(&mut self, y: usize) {
        let x = self.cursor.x;
        self.goto(x, y);
    }

    /// Writing over half of a wide character clears the other half.
    fn break_wide(&mut self, y: usize, x: usize) {
        let blank = self.blank();
        let row = &mut self.grid[y].cells;
        let f = row[x].attr.flags;
        if f & flags::SPACER != 0 && x > 0 {
            row[x - 1] = blank;
        }
        if f & flags::WIDE != 0 && x + 1 < row.len() {
            row[x + 1] = blank;
        }
    }

    fn erase_cells(&mut self, y: usize, from: usize, to: usize) {
        let to = to.min(self.cols);
        if from >= to {
            return;
        }
        self.break_wide(y, from);
        self.break_wide(y, to - 1);
        let blank = self.blank();
        let row = &mut self.grid[y];
        row.cells[from..to].fill(blank);
        if to == self.cols {
            row.wrapped = false;
        }
        self.version += 1;
    }

    fn erase_lines(&mut self, from: usize, to: usize) {
        for y in from..to {
            self.erase_cells(y, 0, self.cols);
        }
    }

    /// Fix wide characters cut by shifting cells (ICH, DCH).
    fn fix_wide(&mut self, y: usize) {
        let blank = self.blank();
        let cells = &mut self.grid[y].cells;
        let n = cells.len();
        for x in 0..n {
            let f = cells[x].attr.flags;
            let lone_wide = f & flags::WIDE != 0 && (x + 1 >= n || cells[x + 1].attr.flags & flags::SPACER == 0);
            let lone_spacer = f & flags::SPACER != 0 && (x == 0 || cells[x - 1].attr.flags & flags::WIDE == 0);
            if lone_wide || lone_spacer {
                cells[x] = blank;
            }
        }
    }

    fn print_char(&mut self, c: char) {
        let c = match self.charsets[self.shift] {
            Charset::LineDrawing => line_drawing(c),
            Charset::Ascii => c,
        };
        // A character that continues the grapheme cluster of the one before
        // (a combining mark, a joiner, the second half of a flag, a skin
        // tone) goes into the same cell.
        let starts_cluster = self.breaker.push(c);
        if let Some(at) = self.cluster_cell.filter(|_| !starts_cluster) {
            self.extend_cluster(at, c);
            return;
        }
        let w = char_width(c);
        if w == 0 {
            // a mark or joiner with nothing to join
            return;
        }
        if self.cursor.pending_wrap && self.modes.autowrap {
            self.grid[self.cursor.y].wrapped = true;
            self.cursor.x = 0;
            self.index();
        }
        if w == 2 && self.cursor.x + 1 >= self.cols {
            if self.cols < 2 {
                return;
            }
            if self.modes.autowrap {
                // a wide character does not fit in the last column: wrap first
                let (x, y) = (self.cursor.x, self.cursor.y);
                self.erase_cells(y, x, x + 1);
                self.grid[y].wrapped = true;
                self.cursor.x = 0;
                self.index();
            } else {
                self.cursor.x = self.cols - 2;
            }
        }
        let (x, y) = (self.cursor.x, self.cursor.y);
        if self.modes.insert {
            self.insert_cells(w);
        }
        self.break_wide(y, x);
        if w == 2 {
            self.break_wide(y, x + 1);
        }
        let attr = self.cursor.attr;
        let row = &mut self.grid[y].cells;
        if w == 2 {
            row[x] = Cell { ch: c, attr: Attr { flags: attr.flags | flags::WIDE, ..attr }, cluster: 0 };
            row[x + 1] = Cell { ch: ' ', attr: Attr { flags: attr.flags | flags::SPACER, ..attr }, cluster: 0 };
        } else {
            row[x] = Cell { ch: c, attr, cluster: 0 };
        }
        self.cluster_cell = Some((x, y));
        if x + w >= self.cols {
            self.cursor.x = self.cols - 1;
            self.cursor.pending_wrap = true;
        } else {
            self.cursor.x = x + w;
        }
        self.last_char = Some(c);
        self.version += 1;
    }

    /// Add `c` to the cluster in cell `(x, y)`. A cluster that now shows as
    /// an emoji (U+FE0F after a text symbol, a keycap, a flag) takes two
    /// cells: the cell becomes wide when the next cell is free for it.
    fn extend_cluster(&mut self, (x, y): (usize, usize), c: char) {
        let cols = self.cols;
        let Some(text) = self.grid[y].extend_cluster(x, c) else { return };
        let widen = rf_text::grapheme::is_emoji_cluster(text) && !self.grid[y].cells[x].attr.has(flags::WIDE);
        self.version += 1;
        // only right after the character was printed: the cursor is just behind it
        if !widen || x + 1 >= cols || self.cursor.y != y || self.cursor.x != x + 1 || self.cursor.pending_wrap {
            return;
        }
        self.break_wide(y, x + 1);
        let row = &mut self.grid[y].cells;
        row[x].attr.flags |= flags::WIDE;
        let attr = row[x].attr;
        row[x + 1] = Cell { ch: ' ', attr: Attr { flags: (attr.flags & !flags::WIDE) | flags::SPACER, ..attr }, cluster: 0 };
        if x + 2 >= cols {
            self.cursor.x = cols - 1;
            self.cursor.pending_wrap = true;
        } else {
            self.cursor.x = x + 2;
        }
    }

    /// Something other than printing happened: the next character starts a
    /// new cluster, whatever it is.
    fn end_cluster(&mut self) {
        self.cluster_cell = None;
        self.breaker.reset();
    }

    fn insert_cells(&mut self, n: usize) {
        let (x, y) = (self.cursor.x, self.cursor.y);
        let n = n.min(self.cols - x);
        let blank = self.blank();
        self.break_wide(y, x);
        let cells = &mut self.grid[y].cells;
        cells[x..].rotate_right(n);
        cells[x..x + n].fill(blank);
        self.fix_wide(y);
        self.version += 1;
    }

    fn delete_cells(&mut self, n: usize) {
        let (x, y) = (self.cursor.x, self.cursor.y);
        let n = n.min(self.cols - x);
        let blank = self.blank();
        self.break_wide(y, x);
        let cols = self.cols;
        let cells = &mut self.grid[y].cells;
        cells[x..].rotate_left(n);
        cells[cols - n..].fill(blank);
        self.fix_wide(y);
        self.version += 1;
    }

    fn insert_lines(&mut self, n: usize) {
        let y = self.cursor.y;
        if y < self.top || y > self.bottom {
            return;
        }
        let n = n.min(self.bottom - y + 1);
        let blank = self.blank();
        for _ in 0..n {
            let mut r = self.grid.remove(self.bottom).unwrap();
            r.reset(self.cols, blank);
            self.grid.insert(y, r);
        }
        self.cursor.x = 0;
        self.cursor.pending_wrap = false;
        self.version += 1;
    }

    fn delete_lines(&mut self, n: usize) {
        let y = self.cursor.y;
        if y < self.top || y > self.bottom {
            return;
        }
        let n = n.min(self.bottom - y + 1);
        let blank = self.blank();
        for _ in 0..n {
            let mut r = self.grid.remove(y).unwrap();
            r.reset(self.cols, blank);
            self.grid.insert(self.bottom, r);
        }
        self.cursor.x = 0;
        self.cursor.pending_wrap = false;
        self.version += 1;
    }

    fn save_cursor(&mut self) {
        self.saved[self.alt_active as usize] = Saved { cursor: self.cursor, origin: self.modes.origin, charsets: self.charsets, shift: self.shift };
    }

    fn restore_cursor(&mut self) {
        let s = self.saved[self.alt_active as usize];
        self.cursor = s.cursor;
        self.cursor.x = self.cursor.x.min(self.cols - 1);
        self.cursor.y = self.cursor.y.min(self.rows - 1);
        self.modes.origin = s.origin;
        self.charsets = s.charsets;
        self.shift = s.shift;
        self.version += 1;
    }

    fn set_alt_screen(&mut self, on: bool, clear: bool) {
        if on == self.alt_active {
            return;
        }
        std::mem::swap(&mut self.grid, &mut self.other);
        self.alt_active = on;
        if on && clear {
            let blank = Cell::blank(self.cursor.attr);
            for r in &mut self.grid {
                r.reset(self.cols, blank);
            }
        }
        self.view_offset = 0;
        self.top = 0;
        self.bottom = self.rows - 1;
        self.version += 1;
    }

    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            let mut x = self.cursor.x + 1;
            while x < self.cols && !self.tabs[x] {
                x += 1;
            }
            self.cursor.x = x.min(self.cols - 1);
        }
        self.cursor.pending_wrap = false;
    }

    fn back_tab(&mut self, n: usize) {
        for _ in 0..n {
            let mut x = self.cursor.x;
            while x > 0 {
                x -= 1;
                if self.tabs[x] {
                    break;
                }
            }
            self.cursor.x = x;
        }
        self.cursor.pending_wrap = false;
    }

    /// Back to the power-on state (RIS). The size and the scrollback stay.
    pub fn reset(&mut self) {
        let (cols, rows) = (self.cols, self.rows);
        self.set_alt_screen(false, false);
        for r in self.grid.iter_mut().chain(self.other.iter_mut()) {
            r.reset(cols, Cell::default());
        }
        self.cursor = Cursor::default();
        self.saved = [Saved::default(); 2];
        self.top = 0;
        self.bottom = rows - 1;
        self.modes = Modes::default();
        self.tabs = default_tabs(cols);
        self.charsets = [Charset::Ascii; 2];
        self.shift = 0;
        self.version += 1;
    }

    fn soft_reset(&mut self) {
        let m = Modes::default();
        self.modes.insert = false;
        self.modes.origin = false;
        self.modes.autowrap = true;
        self.modes.cursor_visible = true;
        self.modes.app_cursor = m.app_cursor;
        self.modes.app_keypad = m.app_keypad;
        self.top = 0;
        self.bottom = self.rows - 1;
        self.cursor.attr = Attr::default();
        self.cursor.pending_wrap = false;
        self.charsets = [Charset::Ascii; 2];
        self.shift = 0;
        self.saved[self.alt_active as usize] = Saved::default();
        self.version += 1;
    }

    fn set_mode(&mut self, private: bool, mode: u16, on: bool) {
        if !private {
            match mode {
                4 => self.modes.insert = on,
                20 => self.modes.newline = on,
                _ => {}
            }
            return;
        }
        match mode {
            1 => self.modes.app_cursor = on,
            6 => {
                self.modes.origin = on;
                self.goto(0, 0);
            }
            7 => self.modes.autowrap = on,
            9 => self.modes.mouse = if on { MouseMode::Press } else { MouseMode::Off },
            12 => self.modes.cursor_blink = on,
            25 => self.modes.cursor_visible = on,
            47 => self.set_alt_screen(on, false),
            1000 => self.modes.mouse = if on { MouseMode::Click } else { MouseMode::Off },
            1002 => self.modes.mouse = if on { MouseMode::Drag } else { MouseMode::Off },
            1003 => self.modes.mouse = if on { MouseMode::Motion } else { MouseMode::Off },
            1004 => self.modes.focus_events = on,
            1006 => self.modes.mouse_sgr = on,
            1047 => {
                if !on && self.alt_active {
                    let blank = Cell::default();
                    for r in &mut self.grid {
                        r.reset(self.cols, blank);
                    }
                }
                self.set_alt_screen(on, false);
            }
            1048 => {
                if on { self.save_cursor() } else { self.restore_cursor() }
            }
            1049 => {
                if on {
                    self.save_cursor();
                    self.set_alt_screen(true, true);
                } else {
                    self.set_alt_screen(false, false);
                    self.restore_cursor();
                }
            }
            2004 => self.modes.bracketed_paste = on,
            _ => {}
        }
        self.version += 1;
    }

    fn sgr(&mut self, params: &Params) {
        let a = &mut self.cursor.attr;
        if params.is_empty() {
            *a = Attr::default();
            return;
        }
        let mut it = params.groups();
        while let Some(g) = it.next() {
            match g[0] {
                0 => *a = Attr::default(),
                1 => a.flags |= flags::BOLD,
                2 => a.flags |= flags::FAINT,
                3 => a.flags |= flags::ITALIC,
                4 => {
                    // 4:0 turns it off; 4:1..4:5 are underline styles
                    if g.get(1) == Some(&0) { a.flags &= !flags::UNDERLINE } else { a.flags |= flags::UNDERLINE }
                }
                5 | 6 => a.flags |= flags::BLINK,
                7 => a.flags |= flags::INVERSE,
                8 => a.flags |= flags::HIDDEN,
                9 => a.flags |= flags::STRIKE,
                21 => a.flags |= flags::UNDERLINE,
                22 => a.flags &= !(flags::BOLD | flags::FAINT),
                23 => a.flags &= !flags::ITALIC,
                24 => a.flags &= !flags::UNDERLINE,
                25 => a.flags &= !flags::BLINK,
                27 => a.flags &= !flags::INVERSE,
                28 => a.flags &= !flags::HIDDEN,
                29 => a.flags &= !flags::STRIKE,
                n @ 30..=37 => a.fg = Color::Indexed((n - 30) as u8),
                38 => {
                    if let Some(c) = extended_color(g, &mut it) {
                        a.fg = c;
                    }
                }
                39 => a.fg = Color::Default,
                n @ 40..=47 => a.bg = Color::Indexed((n - 40) as u8),
                48 => {
                    if let Some(c) = extended_color(g, &mut it) {
                        a.bg = c;
                    }
                }
                49 => a.bg = Color::Default,
                58 => {
                    // underline color: read and ignore
                    let _ = extended_color(g, &mut it);
                }
                n @ 90..=97 => a.fg = Color::Indexed((n - 90 + 8) as u8),
                n @ 100..=107 => a.bg = Color::Indexed((n - 100 + 8) as u8),
                _ => {}
            }
        }
    }

    fn report(&mut self, s: &str) {
        self.responses.extend_from_slice(s.as_bytes());
    }
}

/// `38;5;n`, `38;2;r;g;b` and the colon forms `38:5:n`, `38:2::r:g:b`, `38:2:r:g:b`.
fn extended_color<'a>(g: &[u16], rest: &mut impl Iterator<Item = &'a [u16]>) -> Option<Color> {
    let c = |v: u16| v.min(255) as u8;
    if g.len() > 1 {
        return match g[1] {
            5 => g.get(2).map(|&i| Color::Indexed(c(i))),
            2 if g.len() >= 6 => Some(Color::Rgb(c(g[3]), c(g[4]), c(g[5]))),
            2 if g.len() == 5 => Some(Color::Rgb(c(g[2]), c(g[3]), c(g[4]))),
            _ => None,
        };
    }
    match rest.next()?.first()? {
        5 => Some(Color::Indexed(c(rest.next()?[0]))),
        2 => {
            let (r, g, b) = (rest.next()?[0], rest.next()?[0], rest.next()?[0]);
            Some(Color::Rgb(c(r), c(g), c(b)))
        }
        _ => None,
    }
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|x| x % 8 == 0 && x > 0).collect()
}

fn resize_row(row: &mut Row, cols: usize, blank: Cell) {
    if row.cells.len() > cols {
        row.cells.truncate(cols);
        if let Some(last) = row.cells.last_mut()
            && last.attr.has(flags::WIDE)
        {
            *last = blank;
        }
    } else {
        row.cells.resize(cols, blank);
    }
}

/// DEC special graphics (`ESC ( 0`) to Unicode.
fn line_drawing(c: char) -> char {
    const MAP: &[char; 32] = &[
        '◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼', '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·', ' ',
    ];
    match c {
        '`'..='~' => MAP[c as usize - 0x60],
        _ => c,
    }
}

impl Perform for Screen {
    fn print(&mut self, c: char) {
        self.print_char(c);
    }

    fn execute(&mut self, b: u8) {
        self.end_cluster();
        match b {
            0x07 => self.bell = true,
            0x08 => {
                if self.cursor.pending_wrap {
                    self.cursor.pending_wrap = false;
                } else if self.cursor.x > 0 {
                    self.cursor.x -= 1;
                }
            }
            0x09 => self.tab(1),
            0x0A..=0x0C => {
                self.index();
                if self.modes.newline {
                    self.cursor.x = 0;
                }
            }
            0x0D => {
                self.cursor.x = 0;
                self.cursor.pending_wrap = false;
            }
            0x0E => self.shift = 1,
            0x0F => self.shift = 0,
            _ => return,
        }
        self.version += 1;
    }

    fn csi_dispatch(&mut self, p: &Params, inter: &[u8], ignore: bool, action: u8) {
        self.end_cluster();
        if ignore {
            return;
        }
        let n = |i: usize| p.get_or(i, 1) as usize;
        let (x, y) = (self.cursor.x, self.cursor.y);
        match (inter, action) {
            ([], b'@') => self.insert_cells(n(0)),
            ([], b'A') => {
                let min = if y >= self.top { self.top } else { 0 };
                self.cursor.y = y.saturating_sub(n(0)).max(min);
                self.cursor.pending_wrap = false;
            }
            ([], b'B') | ([], b'e') => {
                let max = if y <= self.bottom { self.bottom } else { self.rows - 1 };
                self.cursor.y = (y + n(0)).min(max);
                self.cursor.pending_wrap = false;
            }
            ([], b'C') | ([], b'a') => {
                self.cursor.x = (x + n(0)).min(self.cols - 1);
                self.cursor.pending_wrap = false;
            }
            ([], b'D') => {
                self.cursor.x = x.saturating_sub(n(0));
                self.cursor.pending_wrap = false;
            }
            ([], b'E') => {
                let max = if y <= self.bottom { self.bottom } else { self.rows - 1 };
                self.cursor.y = (y + n(0)).min(max);
                self.cursor.x = 0;
                self.cursor.pending_wrap = false;
            }
            ([], b'F') => {
                let min = if y >= self.top { self.top } else { 0 };
                self.cursor.y = y.saturating_sub(n(0)).max(min);
                self.cursor.x = 0;
                self.cursor.pending_wrap = false;
            }
            ([], b'G') | ([], b'`') => {
                self.cursor.x = (n(0) - 1).min(self.cols - 1);
                self.cursor.pending_wrap = false;
            }
            ([], b'H') | ([], b'f') => self.goto(n(1) - 1, n(0) - 1),
            ([], b'I') => self.tab(n(0)),
            ([], b'J') | ([b'?'], b'J') => match p.get(0) {
                0 => {
                    self.erase_cells(y, x, self.cols);
                    self.erase_lines(y + 1, self.rows);
                }
                1 => {
                    self.erase_lines(0, y);
                    self.erase_cells(y, 0, x + 1);
                }
                2 => self.erase_lines(0, self.rows),
                3 => {
                    self.scrollback.clear();
                    self.view_offset = 0;
                }
                _ => {}
            },
            ([], b'K') | ([b'?'], b'K') => match p.get(0) {
                0 => self.erase_cells(y, x, self.cols),
                1 => self.erase_cells(y, 0, x + 1),
                2 => self.erase_cells(y, 0, self.cols),
                _ => {}
            },
            ([], b'L') => self.insert_lines(n(0)),
            ([], b'M') => self.delete_lines(n(0)),
            ([], b'P') => self.delete_cells(n(0)),
            ([], b'S') => self.scroll_up(n(0)),
            ([], b'T') => self.scroll_down(n(0)),
            ([], b'X') => {
                let to = x + n(0);
                self.erase_cells(y, x, to);
            }
            ([], b'Z') => self.back_tab(n(0)),
            ([], b'b') => {
                if let Some(c) = self.last_char {
                    for _ in 0..n(0).min(65535) {
                        self.print_char(c);
                    }
                }
            }
            ([], b'c') if p.get(0) == 0 => self.report("\x1b[?62;22c"),
            ([b'>'], b'c') if p.get(0) == 0 => self.report("\x1b[>1;10;0c"),
            ([], b'd') => self.goto_y(n(0) - 1),
            ([], b'g') => match p.get(0) {
                0 => self.tabs[x] = false,
                3 => self.tabs.fill(false),
                _ => {}
            },
            ([], b'h') | ([], b'l') | ([b'?'], b'h') | ([b'?'], b'l') => {
                let private = inter == b"?";
                for &m in p.values() {
                    self.set_mode(private, m, action == b'h');
                }
            }
            ([], b'm') => self.sgr(p),
            ([], b'n') => match p.get(0) {
                5 => self.report("\x1b[0n"),
                6 => {
                    let row = if self.modes.origin { y - self.top } else { y };
                    let s = format!("\x1b[{};{}R", row + 1, x + 1);
                    self.report(&s);
                }
                _ => {}
            },
            ([], b'r') => {
                let top = p.get_or(0, 1) as usize - 1;
                let bottom = (p.get_or(1, self.rows as u16) as usize).min(self.rows) - 1;
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.goto(0, 0);
                }
            }
            ([], b's') => self.save_cursor(),
            ([], b'u') => self.restore_cursor(),
            ([b' '], b'q') => {
                let (shape, blink) = match p.get(0) {
                    0 | 1 => (CursorShape::Block, true),
                    2 => (CursorShape::Block, false),
                    3 => (CursorShape::Underline, true),
                    4 => (CursorShape::Underline, false),
                    5 => (CursorShape::Bar, true),
                    6 => (CursorShape::Bar, false),
                    _ => (self.modes.cursor_shape, self.modes.cursor_blink),
                };
                self.modes.cursor_shape = shape;
                self.modes.cursor_blink = blink;
            }
            ([b'!'], b'p') => self.soft_reset(),
            _ => return,
        }
        self.version += 1;
    }

    fn esc_dispatch(&mut self, inter: &[u8], ignore: bool, b: u8) {
        self.end_cluster();
        if ignore {
            return;
        }
        match (inter, b) {
            ([], b'7') => self.save_cursor(),
            ([], b'8') => self.restore_cursor(),
            ([], b'D') => self.index(),
            ([], b'E') => {
                self.cursor.x = 0;
                self.index();
            }
            ([], b'H') => self.tabs[self.cursor.x] = true,
            ([], b'M') => self.reverse_index(),
            ([], b'c') => self.reset(),
            ([], b'=') => self.modes.app_keypad = true,
            ([], b'>') => self.modes.app_keypad = false,
            ([b'('], c) | ([b')'], c) => {
                let g = (inter[0] == b')') as usize;
                self.charsets[g] = if c == b'0' { Charset::LineDrawing } else { Charset::Ascii };
            }
            ([b'#'], b'8') => {
                // DECALN: fill the screen with 'E'
                let e = Cell { ch: 'E', attr: Attr::default(), cluster: 0 };
                for r in &mut self.grid {
                    r.cells.fill(e);
                }
            }
            _ => return,
        }
        self.version += 1;
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell: bool) {
        self.end_cluster();
        match params {
            [b"0", rest @ ..] | [b"2", rest @ ..] => {
                // the title may itself contain ';'
                let title = rest.iter().map(|p| String::from_utf8_lossy(p)).collect::<Vec<_>>().join(";");
                if title != self.title {
                    self.title = title;
                    self.title_changed = true;
                }
            }
            _ => {}
        }
    }
}
