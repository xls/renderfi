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
    /// The character, or the first one of a grapheme cluster.
    pub ch: char,
    pub attr: Attr,
    /// 0: the cell holds just `ch`. Else the cell holds a grapheme cluster
    /// of several characters (a letter with marks, an emoji sequence): its
    /// text is [`Row::cluster`]. The number only means something in the
    /// cell's own row.
    pub cluster: u16,
}

impl Default for Cell {
    fn default() -> Self {
        Cell { ch: ' ', attr: Attr::default(), cluster: 0 }
    }
}

impl Cell {
    /// An empty cell with the background of `attr` (erase uses the current
    /// background color, like xterm).
    pub fn blank(attr: Attr) -> Cell {
        Cell { ch: ' ', attr: Attr { fg: Color::Default, bg: attr.bg, flags: 0 }, cluster: 0 }
    }
}

/// One line of cells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// The line continues on the next one (auto-wrap happened here).
    pub wrapped: bool,
    /// The texts of the grapheme clusters of this line: `Cell::cluster - 1`
    /// is an index into it. Empty for most lines.
    clusters: Vec<Box<str>>,
}

impl Row {
    pub fn new(cols: usize, blank: Cell) -> Row {
        Row { cells: vec![blank; cols], wrapped: false, clusters: Vec::new() }
    }

    /// Clear to `blank`, keeping the allocation.
    pub fn reset(&mut self, cols: usize, blank: Cell) {
        self.cells.clear();
        self.cells.resize(cols, blank);
        self.wrapped = false;
        self.clusters.clear();
    }

    /// The text of a cell of this row that holds a grapheme cluster of
    /// several characters. `None`: the cell holds just `cell.ch`.
    pub fn cluster(&self, cell: &Cell) -> Option<&str> {
        self.clusters.get((cell.cluster as usize).checked_sub(1)?).map(|s| &**s)
    }

    /// The cluster texts of this row (to tell whether they changed).
    pub fn clusters(&self) -> &[Box<str>] {
        &self.clusters
    }

    /// Add `c` to the cluster of cell `x`. Returns the new text. `None`:
    /// the row holds too many clusters (the character is dropped).
    pub(crate) fn extend_cluster(&mut self, x: usize, c: char) -> Option<&str> {
        // texts of cells that were overwritten pile up: drop them when there are many
        if self.clusters.len() > 2 * self.cells.len() + 16 {
            let old = std::mem::take(&mut self.clusters);
            for cell in &mut self.cells {
                if let Some(text) = old.get((cell.cluster as usize).wrapping_sub(1)) {
                    self.clusters.push(text.clone());
                    cell.cluster = self.clusters.len() as u16;
                }
            }
        }
        let cell = self.cells[x];
        let mut text = match self.cluster(&cell) {
            Some(t) => t.to_string(),
            None => cell.ch.to_string(),
        };
        text.push(c);
        match (cell.cluster as usize).checked_sub(1) {
            // only this cell uses the text: replace it
            Some(i) => self.clusters[i] = text.into(),
            None if self.clusters.len() < u16::MAX as usize => {
                self.clusters.push(text.into());
                self.cells[x].cluster = self.clusters.len() as u16;
            }
            None => return None,
        }
        self.cluster(&self.cells[x])
    }

    /// Add the text of `cell` to `out`.
    pub fn push_text(&self, cell: &Cell, out: &mut String) {
        match self.cluster(cell) {
            Some(t) => out.push_str(t),
            None => out.push(cell.ch),
        }
    }

    /// The text of cells `from..to` (spacers skipped). `trim` cuts trailing spaces.
    pub fn text(&self, from: usize, to: usize, trim: bool) -> String {
        let to = to.min(self.cells.len());
        let mut s = String::new();
        self.cells[from.min(to)..to].iter().filter(|c| !c.attr.has(flags::SPACER)).for_each(|c| self.push_text(c, &mut s));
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
