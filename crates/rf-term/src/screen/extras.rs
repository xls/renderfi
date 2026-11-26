//! Rare cell attributes kept outside the cell: underline colors (`CSI 58`),
//! OSC 8 hyperlinks and kitty unicode placeholder positions.
//!
//! A cell has a 16-bit index ([`Attr::extra`]) into a table of [`Extra`]
//! values. Equal values share one entry. When the table or the link list
//! is full, entries no cell uses any more are dropped (a scan of all
//! cells, rare).

use super::Screen;
use crate::cell::{Attr, Cell, Color, Extra, Row};
use crate::graphics::{Placement, Protocol};
use std::collections::HashMap;

/// Most links kept before unused ones are dropped.
const MAX_LINKS: usize = 1 << 16;
/// The longest link kept (longer ones are ignored, like kitty).
pub const MAX_URI: usize = 2083;

/// The table of rare attributes and the hyperlinks.
pub(super) struct Extras {
    /// Index 0 is the default (nothing).
    table: Vec<Extra>,
    index: HashMap<Extra, u16>,
    /// Hyperlinks: (the program's id, the URI). Link 0 is "no link".
    links: Vec<(String, String)>,
    /// Links that have an id, so the same id and URI give the same link.
    link_ids: HashMap<(String, String), u32>,
}

impl Default for Extras {
    fn default() -> Self {
        Extras { table: vec![Extra::default()], index: HashMap::new(), links: vec![(String::new(), String::new())], link_ids: HashMap::new() }
    }
}

impl Extras {
    fn get(&self, i: u16) -> Extra {
        self.table.get(i as usize).copied().unwrap_or_default()
    }

    /// The index of `e`, adding it when new. `None` when the table is full.
    fn intern(&mut self, e: Extra) -> Option<u16> {
        if e == Extra::default() {
            return Some(0);
        }
        if let Some(&i) = self.index.get(&e) {
            return Some(i);
        }
        if self.table.len() > u16::MAX as usize {
            return None;
        }
        let i = self.table.len() as u16;
        self.table.push(e);
        self.index.insert(e, i);
        Some(i)
    }
}

/// The diacritics that give a placeholder's row and column (0, 1, 2, ...),
/// from kitty's `rowcolumn-diacritics.txt`.
const DIACRITICS: &[(u32, u32)] = &[
    (0x0305, 0x0305),
    (0x030D, 0x030E),
    (0x0310, 0x0310),
    (0x0312, 0x0312),
    (0x033D, 0x033F),
    (0x0346, 0x0346),
    (0x034A, 0x034C),
    (0x0350, 0x0352),
    (0x0357, 0x0357),
    (0x035B, 0x035B),
    (0x0363, 0x036F),
    (0x0483, 0x0487),
    (0x0592, 0x0595),
    (0x0597, 0x0599),
    (0x059C, 0x05A1),
    (0x05A8, 0x05A9),
    (0x05AB, 0x05AC),
    (0x05AF, 0x05AF),
    (0x05C4, 0x05C4),
    (0x0610, 0x0617),
    (0x0657, 0x065B),
    (0x065D, 0x065E),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E2),
    (0x06E4, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EB, 0x06EC),
    (0x0730, 0x0730),
    (0x0732, 0x0733),
    (0x0735, 0x0736),
    (0x073A, 0x073A),
    (0x073D, 0x073D),
    (0x073F, 0x0741),
    (0x0743, 0x0743),
    (0x0745, 0x0745),
    (0x0747, 0x0747),
    (0x0749, 0x074A),
    (0x07EB, 0x07F1),
    (0x07F3, 0x07F3),
    (0x0816, 0x0819),
    (0x081B, 0x0823),
    (0x0825, 0x0827),
    (0x0829, 0x082D),
    (0x0951, 0x0951),
    (0x0953, 0x0954),
    (0x0F82, 0x0F83),
    (0x0F86, 0x0F87),
    (0x135D, 0x135F),
    (0x17DD, 0x17DD),
    (0x193A, 0x193A),
    (0x1A17, 0x1A17),
    (0x1A75, 0x1A7C),
    (0x1B6B, 0x1B6B),
    (0x1B6D, 0x1B73),
    (0x1CD0, 0x1CD2),
    (0x1CDA, 0x1CDB),
    (0x1CE0, 0x1CE0),
    (0x1DC0, 0x1DC1),
    (0x1DC3, 0x1DC9),
    (0x1DCB, 0x1DCC),
    (0x1DD1, 0x1DE6),
    (0x1DFE, 0x1DFE),
    (0x20D0, 0x20D1),
    (0x20D4, 0x20D7),
    (0x20DB, 0x20DC),
    (0x20E1, 0x20E1),
    (0x20E7, 0x20E7),
    (0x20E9, 0x20E9),
    (0x20F0, 0x20F0),
    (0x2CEF, 0x2CF1),
    (0x2DE0, 0x2DFF),
    (0xA66F, 0xA66F),
    (0xA67C, 0xA67D),
    (0xA6F0, 0xA6F1),
    (0xA8E0, 0xA8F1),
    (0xAAB0, 0xAAB0),
    (0xAAB2, 0xAAB3),
    (0xAAB7, 0xAAB8),
    (0xAABE, 0xAABF),
    (0xAAC1, 0xAAC1),
    (0xFE20, 0xFE26),
    (0x10A0F, 0x10A0F),
    (0x10A38, 0x10A38),
    (0x1D185, 0x1D189),
    (0x1D1AA, 0x1D1AD),
    (0x1D242, 0x1D244),
];

/// The number a diacritic stands for, if it is one of [`DIACRITICS`].
fn diacritic(c: char) -> Option<u16> {
    let cp = c as u32;
    let mut n = 0;
    for &(lo, hi) in DIACRITICS {
        if (lo..=hi).contains(&cp) {
            return Some((n + cp - lo) as u16);
        }
        n += hi - lo + 1;
    }
    None
}

/// The kitty unicode placeholder character.
pub const PLACEHOLDER: char = '\u{10EEEE}';

/// A 24-bit (or 8-bit) id from a color, as kitty's placeholders encode it.
fn color_id(c: Color) -> u32 {
    match c {
        Color::Default => 0,
        Color::Indexed(i) => i as u32,
        Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
    }
}

impl Screen {
    /// The rare attributes of a cell: its underline color, hyperlink and
    /// placeholder data.
    pub fn extra(&self, attr: &Attr) -> Extra {
        self.extras.get(attr.extra)
    }

    /// The URI of hyperlink `link` ([`Extra::link`]).
    pub fn link(&self, link: u32) -> Option<&str> {
        self.extras.links.get(link as usize).filter(|_| link != 0).map(|(_, uri)| uri.as_str())
    }

    /// The hyperlink of a cell, if any: (link, URI).
    pub fn cell_link(&self, cell: &Cell) -> Option<(u32, &str)> {
        let link = self.extra(&cell.attr).link;
        self.link(link).map(|u| (link, u))
    }

    /// Change the current attributes' extra with `f`.
    pub(super) fn update_extra(&mut self, f: impl FnOnce(&mut Extra)) {
        let mut e = self.extras.get(self.cursor.attr.extra);
        f(&mut e);
        let i = match self.extras.intern(e) {
            Some(i) => i,
            None => {
                self.gc_extras();
                self.extras.intern(e).unwrap_or(0)
            }
        };
        self.cursor.attr.extra = i;
    }

    /// `OSC 8 ; params ; URI`: start (or with an empty URI, end) a hyperlink.
    pub(super) fn hyperlink(&mut self, params: &[u8], uri: &[u8]) {
        if uri.is_empty() || uri.len() > MAX_URI {
            self.update_extra(|e| e.link = 0);
            return;
        }
        let uri = String::from_utf8_lossy(uri).into_owned();
        let id = params.split(|&b| b == b':').find_map(|kv| kv.strip_prefix(b"id=")).map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
        if self.extras.links.len() >= MAX_LINKS {
            self.gc_extras();
        }
        let x = &mut self.extras;
        let link = if !id.is_empty()
            && let Some(&l) = x.link_ids.get(&(id.clone(), uri.clone()))
        {
            l
        } else if x.links.len() >= MAX_LINKS {
            0
        } else {
            let l = x.links.len() as u32;
            if !id.is_empty() {
                x.link_ids.insert((id.clone(), uri.clone()), l);
            }
            x.links.push((id, uri));
            l
        };
        self.update_extra(|e| e.link = link);
    }

    /// Drop table entries and links no cell uses (the cells are renumbered).
    pub(super) fn gc_extras(&mut self) {
        let old = std::mem::take(&mut self.extras);
        let mut new = Extras::default();
        let mut map: HashMap<u16, u16> = HashMap::new();
        let mut link_map: HashMap<u32, u32> = HashMap::new();
        let mut renumber = |attr: &mut Attr| {
            if attr.extra == 0 {
                return;
            }
            let to = *map.entry(attr.extra).or_insert_with(|| {
                let mut e = old.get(attr.extra);
                if e.link != 0 {
                    e.link = *link_map.entry(e.link).or_insert_with(|| {
                        let l = new.links.len() as u32;
                        let (id, uri) = old.links[e.link as usize].clone();
                        if !id.is_empty() {
                            new.link_ids.insert((id.clone(), uri.clone()), l);
                        }
                        new.links.push((id, uri));
                        l
                    });
                }
                new.intern(e).unwrap_or(0)
            });
            attr.extra = to;
        };
        let rows: [&mut std::collections::VecDeque<Row>; 3] = [&mut self.grid, &mut self.other, &mut self.scrollback];
        for list in rows {
            for row in list.iter_mut() {
                for c in &mut row.cells {
                    renumber(&mut c.attr);
                }
            }
        }
        renumber(&mut self.cursor.attr);
        for s in &mut self.saved {
            renumber(&mut s.cursor.attr);
        }
        self.extras = new;
        self.version += 1;
    }

    /// A combining character after a placeholder: one of its row, column
    /// or id diacritics.
    pub(super) fn placeholder_mark(&mut self, c: char) {
        if self.last_char != Some(PLACEHOLDER) {
            return;
        }
        let Some(n) = diacritic(c) else { return };
        let x = if self.cursor.pending_wrap { self.cursor.x } else { self.cursor.x.wrapping_sub(1) };
        let y = self.cursor.y;
        let Some(cell) = self.grid[y].cells.get(x).copied() else { return };
        if cell.ch != PLACEHOLDER {
            return;
        }
        let mut e = self.extras.get(cell.attr.extra);
        let Some(slot) = e.placeholder.iter().position(|&v| v == 0) else { return };
        e.placeholder[slot] = n + 1;
        let i = self.extras.intern(e).unwrap_or(cell.attr.extra);
        self.grid[y].cells[x].attr.extra = i;
        self.version += 1;
    }

    /// Placements for the kitty unicode placeholders in view: one per run
    /// of placeholder cells of one image on a row. Rows are view rows (0 is
    /// the top of the view). Empty unless a virtual placement (`U=1`) exists.
    pub fn placeholder_placements(&self) -> Vec<Placement> {
        let mut out = Vec::new();
        if self.graphics.virtual_placements().is_empty() {
            return out;
        }
        let (cw, ch) = self.cell_px;
        for y in 0..self.rows {
            let line = self.view_line(y);
            // the placeholder cell to the left: (fg id, placement id, row, col, id's high byte)
            let mut prev: Option<(u32, u32, u32, u32, u32)> = None;
            // the placement being extended: (index in `out`, image row, first image column)
            let mut run: Option<(usize, u32, u32)> = None;
            for (x, cell) in line.cells.iter().enumerate() {
                if cell.ch != PLACEHOLDER {
                    (prev, run) = (None, None);
                    continue;
                }
                let e = self.extra(&cell.attr);
                let [r, c, hi] = e.placeholder.map(|v| v as u32);
                let (fg, pid) = (color_id(cell.attr.fg), color_id(e.underline));
                // missing diacritics continue the cell to the left (same image and placement)
                let same = prev.filter(|p| p.0 == fg && p.1 == pid);
                let row = if r > 0 { r - 1 } else { same.map_or(0, |p| p.2) };
                let col = match (c, same) {
                    (0, Some(p)) if p.2 == row => p.3 + 1,
                    _ => c.saturating_sub(1),
                };
                let hi = if hi > 0 { hi - 1 } else { same.map_or(0, |p| p.4) };
                prev = Some((fg, pid, row, col, hi));
                let id = fg | (hi & 0xFF) << 24;
                let Some(v) = self.graphics.virtual_placement(id, pid) else {
                    run = None;
                    continue;
                };
                let Some(img) = self.graphics.image(v.uid) else { continue };
                if let Some((i, r0, c0)) = run
                    && out[i].uid == v.uid
                    && out[i].col + out[i].cols == x
                    && r0 == row
                    && c0 + out[i].cols as u32 == col
                {
                    // the next cell of a run: one placement for the run
                    let p: &mut Placement = &mut out[i];
                    p.cols += 1;
                    (p.src, p.offset, p.size) = fit_cell(img.width, img.height, v.cols, v.rows, row, c0, p.cols as u32, (cw, ch));
                    continue;
                }
                let (src, offset, size) = fit_cell(img.width, img.height, v.cols, v.rows, row, col, 1, (cw, ch));
                run = Some((out.len(), row, col));
                out.push(Placement {
                    uid: v.uid,
                    id: v.id,
                    protocol: Protocol::Kitty,
                    row: y as i64,
                    col: x,
                    cols: 1,
                    rows: 1,
                    cut_top: 0,
                    cut_bottom: 0,
                    src,
                    offset,
                    size,
                    z: 0,
                });
            }
        }
        out
    }
}

/// The part of an image fitted into `cols x rows` cells (kept in
/// proportion and centred, as kitty does) that falls in `n` cells from
/// (`row`, `col`): source rectangle in image pixels, offset into the first
/// cell and size, in device pixels.
#[allow(clippy::too_many_arguments)]
fn fit_cell(iw: u32, ih: u32, cols: u32, rows: u32, row: u32, col: u32, n: u32, (cw, ch): (f32, f32)) -> ([u32; 4], (u32, u32), (f32, f32)) {
    let (bw, bh) = (cols.max(1) as f32 * cw, rows.max(1) as f32 * ch);
    let k = (bw / iw as f32).min(bh / ih as f32);
    let (w, h) = (iw as f32 * k, ih as f32 * k);
    let (ox, oy) = ((bw - w) / 2.0, (bh - h) / 2.0);
    // the cells' box, in the fitted image's pixels
    let (x0, y0) = (col as f32 * cw - ox, row as f32 * ch - oy);
    let (x1, y1) = (x0 + n as f32 * cw, y0 + ch);
    let (cx0, cy0, cx1, cy1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
    if cx1 <= cx0 || cy1 <= cy0 {
        return ([0, 0, 1, 1], (0, 0), (0.0, 0.0));
    }
    let src = [(cx0 / k) as u32, (cy0 / k) as u32, (((cx1 - cx0) / k).round() as u32).max(1), (((cy1 - cy0) / k).round() as u32).max(1)];
    (src, ((cx0 - x0) as u32, (cy0 - y0) as u32), (cx1 - cx0, cy1 - cy0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_297_diacritics() {
        let n: u32 = DIACRITICS.iter().map(|&(lo, hi)| hi - lo + 1).sum();
        assert_eq!(n, 297);
        assert_eq!(diacritic('\u{305}'), Some(0));
        assert_eq!(diacritic('\u{30D}'), Some(1));
        assert_eq!(diacritic('\u{1D244}'), Some(296));
        assert_eq!(diacritic('a'), None);
        for &(lo, hi) in DIACRITICS {
            for cp in lo..=hi {
                assert_eq!(crate::char_width(char::from_u32(cp).unwrap()), 0, "U+{cp:04X}");
            }
        }
    }

    #[test]
    fn fitting_keeps_the_aspect() {
        // a 100x50 image in 4x4 cells of 10x20: 40 wide, 20 high, centred vertically (30 above)
        let (src, off, size) = fit_cell(100, 50, 4, 4, 1, 0, 4, (10.0, 20.0));
        assert_eq!((src, off, size), ([0, 0, 100, 25], (0, 10), (40.0, 10.0)));
        // the top row is empty
        assert_eq!(fit_cell(100, 50, 4, 4, 0, 0, 4, (10.0, 20.0)).2, (0.0, 0.0));
    }
}
