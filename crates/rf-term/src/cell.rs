//! Cells, colors and attributes.

/// A cell color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    /// The theme's default foreground or background.
    #[default]
    Default,
    /// One of the 256 palette colors (0-15 come from the theme).
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Attribute flags of a cell.
pub mod flags {
    pub const BOLD: u16 = 1;
    pub const FAINT: u16 = 2;
    pub const ITALIC: u16 = 4;
    pub const UNDERLINE: u16 = 8;
    pub const BLINK: u16 = 16;
    pub const INVERSE: u16 = 32;
    pub const HIDDEN: u16 = 64;
    pub const STRIKE: u16 = 128;
    /// The first cell of a wide (2-cell) character.
    pub const WIDE: u16 = 256;
    /// The second cell of a wide character (holds no character of its own).
    pub const SPACER: u16 = 512;
}

/// Colors and flags. What SGR sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attr {
    pub fg: Color,
    pub bg: Color,
    pub flags: u16,
}

impl Attr {
    pub fn has(&self, f: u16) -> bool {
        self.flags & f != 0
    }
}

/// One cell of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
}

impl Default for Cell {
    fn default() -> Self {
        Cell { ch: ' ', attr: Attr::default() }
    }
}

impl Cell {
    /// An empty cell with the background of `attr` (erase uses the current
    /// background color, like xterm).
    pub fn blank(attr: Attr) -> Cell {
        Cell { ch: ' ', attr: Attr { fg: Color::Default, bg: attr.bg, flags: 0 } }
    }
}

/// One line of cells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// The line continues on the next one (auto-wrap happened here).
    pub wrapped: bool,
}

impl Row {
    pub fn new(cols: usize, blank: Cell) -> Row {
        Row { cells: vec![blank; cols], wrapped: false }
    }

    /// Clear to `blank`, keeping the allocation.
    pub fn reset(&mut self, cols: usize, blank: Cell) {
        self.cells.clear();
        self.cells.resize(cols, blank);
        self.wrapped = false;
    }

    /// The text of cells `from..to` (spacers skipped). `trim` cuts trailing spaces.
    pub fn text(&self, from: usize, to: usize, trim: bool) -> String {
        let to = to.min(self.cells.len());
        let mut s: String = self.cells[from.min(to)..to].iter().filter(|c| !c.attr.has(flags::SPACER)).map(|c| c.ch).collect();
        if trim {
            s.truncate(s.trim_end_matches(' ').len());
        }
        s
    }
}

/// RGB of a 256-color palette index from 16 up: the 6x6x6 cube, then 24 grays.
/// Indices 0-15 are the theme's and return `None`.
pub fn indexed_rgb(i: u8) -> Option<(u8, u8, u8)> {
    match i {
        0..=15 => None,
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Some((level(i / 36), level((i / 6) % 6), level(i % 6)))
        }
        _ => {
            let g = 8 + (i - 232) * 10;
            Some((g, g, g))
        }
    }
}
