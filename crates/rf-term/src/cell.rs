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
    /// The underline style (with [`UNDERLINE`]): 3 bits, see [`super::UnderlineStyle`].
    pub const UNDERLINE_STYLE: u16 = 7 << 10;
    /// An empty cell left at the end of a wrapped line because a wide
    /// character did not fit there. It is not part of the text.
    pub const WRAP_PAD: u16 = 1 << 13;
}

/// How an underline looks (`CSI 4:n m`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderlineStyle {
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Colors and flags. What SGR sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attr {
    pub fg: Color,
    pub bg: Color,
    pub flags: u16,
    /// Rare attributes (underline color, hyperlink, image placeholder
    /// position): an index into the screen's table (see
    /// [`crate::Screen::extra`]); 0 for none. Small, so a cell stays 16 bytes.
    pub extra: u16,
}

impl Attr {
    pub fn has(&self, f: u16) -> bool {
        self.flags & f != 0
    }

    /// The underline style, or `None` without underline.
    pub fn underline(&self) -> Option<UnderlineStyle> {
        if !self.has(flags::UNDERLINE) {
            return None;
        }
        Some(match (self.flags & flags::UNDERLINE_STYLE) >> 10 {
            1 => UnderlineStyle::Double,
            2 => UnderlineStyle::Curly,
            3 => UnderlineStyle::Dotted,
            4 => UnderlineStyle::Dashed,
            _ => UnderlineStyle::Single,
        })
    }

    /// Set or clear the underline.
    pub fn set_underline(&mut self, style: Option<UnderlineStyle>) {
        self.flags &= !(flags::UNDERLINE | flags::UNDERLINE_STYLE);
        if let Some(s) = style {
            let n = match s {
                UnderlineStyle::Single => 0,
                UnderlineStyle::Double => 1,
                UnderlineStyle::Curly => 2,
                UnderlineStyle::Dotted => 3,
                UnderlineStyle::Dashed => 4,
            };
            self.flags |= flags::UNDERLINE | (n << 10);
        }
    }
}

/// The rare attributes of a cell (see [`Attr::extra`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Extra {
    /// `CSI 58`: the underline color; `Default` is the text color.
    pub underline: Color,
    /// OSC 8 hyperlink (see [`crate::Screen::link`]); 0 for none.
    pub link: u32,
    /// A kitty unicode placeholder: row, column and the high byte of the
    /// image id, from its diacritics, each plus 1 (0 when not given).
    pub placeholder: [u16; 3],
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
        Cell { ch: ' ', attr: Attr { fg: Color::Default, bg: attr.bg, flags: 0, extra: 0 } }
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

    /// True when every cell is an empty default cell.
    pub fn is_blank(&self) -> bool {
        self.cells.iter().all(|c| *c == Cell::default())
    }

    /// The text of cells `from..to` (spacers skipped). `trim` cuts trailing spaces.
    pub fn text(&self, from: usize, to: usize, trim: bool) -> String {
        let to = to.min(self.cells.len());
        let mut s: String = self.cells[from.min(to)..to].iter().filter(|c| !c.attr.has(flags::SPACER | flags::WRAP_PAD)).map(|c| c.ch).collect();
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

#[cfg(test)]
#[test]
fn a_cell_is_16_bytes() {
    assert_eq!(std::mem::size_of::<Cell>(), 16);
}
